use std::time::{Duration, Instant};

/// Time a check reads and waits on, swappable in tests
pub trait Clock {
    /// Time since an arbitrary, fixed origin
    fn now(&self) -> Duration;
    /// Wait for a duration
    fn sleep(&self, duration: Duration);
}

/// The real clock
pub struct SystemClock {
    origin: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self { origin: Instant::now() }
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}
