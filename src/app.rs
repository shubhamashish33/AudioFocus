use std::{
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};

use crate::{
    arbitration::{ArbitrationConfig, ArbitrationEngine, ControllerRegistry},
    com::MtaApartment,
    error::Result,
    events::AudioSessionEvent,
    hardening::{panic::spawn_safe, Watchdog, DiagnosticsCollector},
    identity::IdentitySystem,
    non_smtc::NonSmtcPauseController,
    registry::AudioSessionRegistry,
    shutdown::{join_monitor, ShutdownSignal},
    smtc::{SmtcRuntime, SmtcWorkerMessage},
    wasapi::WasapiSessionMonitor,
};

#[derive(Debug)]
pub struct AudioFocusMonitor {
    polling_interval: Duration,
}

pub struct AudioFocusRuntime {
    arbitration: Option<ArbitrationEngine>,
    smtc_runtime: SmtcRuntime,
    wasapi_worker: thread::JoinHandle<Result<()>>,
    identity_system: Arc<IdentitySystem>,
    pub diagnostics: DiagnosticsCollector,
}

impl AudioFocusMonitor {
    pub fn new(polling_interval: Duration) -> Self {
        Self { polling_interval }
    }

    pub fn start(&self, shutdown: ShutdownSignal, watchdog: Arc<Watchdog>) -> Result<AudioFocusRuntime> {
        watchdog.heartbeat("smtc-session-monitor");
        watchdog.heartbeat("wasapi-session-monitor");
        let polling_interval = self.polling_interval;
        let identity_system = Arc::new(IdentitySystem::new());

        let (smtc_sender, smtc_receiver) = mpsc::channel::<SmtcWorkerMessage>();
        let smtc_controller = crate::smtc::SmtcTransportController::new(smtc_sender.clone());
        let non_smtc_controller = NonSmtcPauseController::start(shutdown.clone())?;

        let controllers = ControllerRegistry::new()
            .with_smtc(smtc_controller)
            .with_non_smtc(non_smtc_controller);

        let arbitration = ArbitrationEngine::start(
            ArbitrationConfig::default(),
            controllers,
        )?;

        let smtc_watchdog = Arc::clone(&watchdog);
        let smtc_runtime = SmtcRuntime::start_with_channel(
            shutdown.clone(),
            Arc::clone(&identity_system),
            arbitration.handle(),
            smtc_sender,
            smtc_receiver,
            smtc_watchdog,
        )?;

        let wasapi_identity = Arc::clone(&identity_system);
        let wasapi_arbitration = arbitration.handle();
        let wasapi_shutdown = shutdown.clone();
        let wasapi_watchdog = Arc::clone(&watchdog);
        
        let wasapi_worker = spawn_safe("wasapi-session-monitor".to_string(), move || {
            run_wasapi_worker(
                wasapi_shutdown,
                polling_interval,
                wasapi_identity,
                wasapi_arbitration,
                wasapi_watchdog,
            )
        });

        Ok(AudioFocusRuntime {
            arbitration: Some(arbitration),
            smtc_runtime,
            wasapi_worker,
            identity_system: Arc::clone(&identity_system),
            diagnostics: DiagnosticsCollector::new(identity_system.registry()),
        })
    }
}

impl AudioFocusRuntime {
    pub fn arbitration(&self) -> &ArbitrationEngine {
        self.arbitration.as_ref().unwrap()
    }

    pub fn cleanup_stale(&self) {
        self.identity_system.cleanup_stale();
    }

    pub fn shutdown(mut self) -> Result<()> {
        let arbitration_result = self
            .arbitration
            .take()
            .map_or(Ok(()), ArbitrationEngine::shutdown);
        let smtc_result = self.smtc_runtime.join();
        let wasapi_result = join_monitor(self.wasapi_worker, "WASAPI worker");
        arbitration_result.and(smtc_result).and(wasapi_result)
    }
}

fn run_wasapi_worker(
    shutdown: ShutdownSignal,
    polling_interval: Duration,
    identity_system: Arc<IdentitySystem>,
    arbitration: crate::arbitration::ArbitrationHandle,
    watchdog: Arc<Watchdog>,
) -> Result<()> {
    let _com = MtaApartment::initialize()?;
    let mut monitor = WasapiSessionMonitor::from_default_render_endpoint()?;
    let mut registry = AudioSessionRegistry::new(identity_system.clone());
    let mut next_endpoint_check = Instant::now() + Duration::from_secs(1);

    while !shutdown.is_requested() {
        watchdog.heartbeat("wasapi-session-monitor");

        let now = Instant::now();
        if now >= next_endpoint_check {
            next_endpoint_check = now + Duration::from_secs(1);
            if let Err(error) = monitor.refresh_default_endpoint() {
                tracing::debug!(%error, "Could not refresh WASAPI default endpoint");
            }
        }
        
        match monitor.snapshot_sessions() {
            Ok(snapshots) => {
                let events = registry.reconcile(snapshots);
                for (event, source) in events {
                    log_event(&event);
                    if let Some(media_event) = media_event_from_session(&event, source) {
                        let _ = arbitration.submit(crate::arbitration::ArbitrationEvent::Media(
                            media_event,
                        ));
                    }
                }
                tracing::debug!(tracked_sessions = registry.len(), "registry reconciled");
            }
            Err(error) => {
                tracing::error!(%error, "failed to snapshot WASAPI sessions; rebuilding endpoint binding");
                thread::sleep(Duration::from_millis(500));
                match WasapiSessionMonitor::from_default_render_endpoint() {
                    Ok(rebuilt) => {
                        monitor = rebuilt;
                        tracing::info!("rebuilt WASAPI default render endpoint binding");
                    }
                    Err(rebuild_error) => {
                        tracing::error!(%rebuild_error, "failed to rebuild WASAPI endpoint binding");
                    }
                }
            }
        }

        thread::sleep(polling_interval);
    }

    Ok(())
}

fn log_event(event: &AudioSessionEvent) {
    let snapshot = event.snapshot();
    tracing::info!(
        event = event.name(),
        process_id = snapshot.process_id,
        session_state = %snapshot.state,
        peak = snapshot.peak,
        session_count = snapshot.session_count,
        "audio session event"
    );
}

fn media_event_from_session(
    event: &AudioSessionEvent,
    source: crate::media_source::MediaSource,
) -> Option<crate::media_events::MediaEvent> {
    match event {
        AudioSessionEvent::SessionStarted(snapshot) => {
            if snapshot.is_audible() {
                Some(crate::media_events::MediaEvent::MediaStarted {
                    source,
                    metadata: Default::default(),
                })
            } else {
                None
            }
        }
        AudioSessionEvent::SessionBecameActive(_) => {
            Some(crate::media_events::MediaEvent::MediaStarted {
                source,
                metadata: Default::default(),
            })
        }
        AudioSessionEvent::SessionStopped(_) => Some(crate::media_events::MediaEvent::MediaStopped {
            source,
            metadata: Default::default(),
        }),
        AudioSessionEvent::SessionBecameInactive(_) => {
            Some(crate::media_events::MediaEvent::MediaPaused {
                source,
                metadata: Default::default(),
            })
        }
    }
}
