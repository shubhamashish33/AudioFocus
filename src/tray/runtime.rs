use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::Duration;
use crate::app::{AudioFocusMonitor, AudioFocusRuntime};
use crate::shutdown::ShutdownSignal;
use crate::tray::icons::TrayIconState;
use crate::hardening::{Watchdog, RecoveryCoordinator};

pub struct RuntimeHost {
    monitor: AudioFocusMonitor,
    runtime: Mutex<Option<AudioFocusRuntime>>,
    shutdown: Mutex<Option<ShutdownSignal>>,
    watchdog: Arc<Watchdog>,
    recovery: RecoveryCoordinator,
    restarting: AtomicBool,
    exiting: AtomicBool,
    lifecycle: Mutex<()>,
}

impl Default for RuntimeHost {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeHost {
    pub fn new() -> Self {
        let watchdog = Arc::new(Watchdog::new(Duration::from_secs(10)));
        Self {
            monitor: AudioFocusMonitor::new(Duration::from_millis(250)),
            runtime: Mutex::new(None),
            shutdown: Mutex::new(None),
            recovery: RecoveryCoordinator::new(Arc::clone(&watchdog)),
            watchdog,
            restarting: AtomicBool::new(false),
            exiting: AtomicBool::new(false),
            lifecycle: Mutex::new(()),
        }
    }

    pub fn start(&self) -> crate::error::Result<()> {
        let shutdown = ShutdownSignal::new();
        let runtime = self.monitor.start(shutdown.clone(), Arc::clone(&self.watchdog))?;

        *self.runtime.lock().unwrap() = Some(runtime);
        *self.shutdown.lock().unwrap() = Some(shutdown);

        tracing::info!("RuntimeHost started AudioFocus service");
        Ok(())
    }

    pub fn request_restart(self: &Arc<Self>) {
        if self.restarting.swap(true, Ordering::AcqRel) {
            return;
        }

        let host = Arc::clone(self);
        let worker = thread::Builder::new()
            .name("audiofocus-recovery".to_string())
            .spawn(move || {
                let _lifecycle = host.lifecycle.lock().unwrap();
                if !host.exiting.load(Ordering::Acquire) {
                    tracing::info!("RuntimeHost restarting AudioFocus service");
                    host.stop_runtime();
                    if !host.exiting.load(Ordering::Acquire) {
                        if let Err(error) = host.start() {
                            tracing::error!(%error, "Failed to restart AudioFocus service");
                        }
                    }
                }
                host.restarting.store(false, Ordering::Release);
            });
        if let Err(error) = worker {
            self.restarting.store(false, Ordering::Release);
            tracing::error!(%error, "Failed to start recovery worker");
        }
    }

    pub fn stop(&self) {
        self.exiting.store(true, Ordering::Release);
        let _lifecycle = self.lifecycle.lock().unwrap();
        self.stop_runtime();
    }

    fn stop_runtime(&self) {
        if let Some(shutdown) = self.shutdown.lock().unwrap().take() {
            shutdown.request_shutdown();
        }
        let runtime = self.runtime.lock().unwrap().take();
        if let Some(runtime) = runtime {
            if let Err(error) = runtime.shutdown() {
                tracing::warn!(%error, "AudioFocus runtime shutdown reported an error");
            }
        }
        tracing::info!("RuntimeHost stopped AudioFocus service");
    }

    pub fn is_active(&self) -> bool {
        self.runtime
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|runtime| runtime.arbitration().is_enabled())
    }

    pub fn toggle_active(&self) {
        if let Some(runtime) = self.runtime.lock().unwrap().as_ref() {
            let next = !runtime.arbitration().is_enabled();
            runtime.arbitration().set_enabled(next);
            tracing::info!(enabled = next, "Arbitration toggled via tray");
        }
    }

    pub fn is_auto_resume(&self) -> bool {
        self.runtime
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|runtime| runtime.arbitration().is_auto_resume_enabled())
    }

    pub fn toggle_auto_resume(&self) {
        if let Some(runtime) = self.runtime.lock().unwrap().as_ref() {
            let next = !runtime.arbitration().is_auto_resume_enabled();
            runtime.arbitration().set_auto_resume(next);
            tracing::info!(enabled = next, "Auto-resume toggled via tray");
        }
    }

    pub fn state(&self) -> TrayIconState {
        if self.is_active() {
            TrayIconState::Active
        } else {
            TrayIconState::Paused
        }
    }

    pub fn open_logs_folder(&self) {
        let path = std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("AudioFocus")
            .join("logs");
        if !path.exists() {
            let _ = std::fs::create_dir_all(&path);
        }

        let _ = std::process::Command::new("explorer")
            .arg(path)
            .spawn();
    }

    pub fn run_maintenance(self: &Arc<Self>) {
        if let Some(runtime) = self.runtime.lock().unwrap().as_ref() {
            runtime.cleanup_stale();
        }
        self.recovery.monitor_and_recover(self);
    }
}
