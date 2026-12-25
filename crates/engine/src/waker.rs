//! Cross-thread wake requests follow the event loop across window replacements.

use std::sync::{Arc, Mutex};
use std::time::Duration;

type Callback = Arc<dyn Fn(Duration) + Send + Sync>;

#[derive(Clone, Default)]
pub struct Waker {
    callback: Arc<Mutex<Option<Callback>>>,
}

impl std::fmt::Debug for Waker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Waker").finish_non_exhaustive()
    }
}

impl Waker {
    pub fn listen(&self, callback: impl Fn(Duration) + Send + Sync + 'static) {
        *self.callback.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(callback));
    }

    pub fn wake(&self) {
        self.wake_after(Duration::ZERO);
    }

    pub fn wake_after(&self, delay: Duration) {
        // A listener may itself replace the window. Never call it under the lock.
        let callback = self
            .callback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(callback) = callback {
            callback(delay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn workers_follow_the_latest_listener() {
        let waker = Waker::default();
        let worker = waker.clone();
        worker.wake();
        let (tx, rx) = mpsc::channel();
        let first = tx.clone();
        waker.listen(move |delay| first.send((1, delay)).unwrap());
        worker.wake();
        waker.listen(move |delay| tx.send((2, delay)).unwrap());
        let wait = Duration::from_millis(75);
        std::thread::spawn(move || worker.wake_after(wait))
            .join()
            .unwrap();
        assert_eq!(rx.try_recv(), Ok((1, Duration::ZERO)));
        assert_eq!(rx.try_recv(), Ok((2, wait)));
        assert!(rx.try_recv().is_err());
    }
}
