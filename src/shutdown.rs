use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::error::{AudioFocusError, Result};

pub(crate) fn join_monitor(worker: JoinHandle<Result<()>>, name: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !worker.is_finished() {
        if Instant::now() >= deadline {
            return Err(AudioFocusError::Thread(format!(
                "{name} did not stop within two seconds"
            )));
        }
        thread::sleep(Duration::from_millis(20));
    }

    worker
        .join()
        .map_err(|_| AudioFocusError::Thread(format!("{name} panicked")))?
}

#[derive(Clone, Debug)]
pub struct ShutdownSignal {
    requested: Arc<AtomicBool>,
}

impl Default for ShutdownSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl ShutdownSignal {
    pub fn new() -> Self {
        Self {
            requested: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn install_ctrlc_handler(&self) -> Result<()> {
        let requested = Arc::clone(&self.requested);
        ctrlc::set_handler(move || {
            requested.store(true, Ordering::SeqCst);
        })?;
        Ok(())
    }

    pub fn is_requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }

    pub fn request_shutdown(&self) {
        self.requested.store(true, Ordering::SeqCst);
    }
}
