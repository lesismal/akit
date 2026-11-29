//! The time channels go by (fit's `Clock`): the wall clock, its timers akio's process-wide timer
//! thread's (`akio::timer::after_send`, akio request A296); or a test's, so that a schedule and a
//! channel's pace are tested on a clock the test moves rather than on time.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akio_media::av::Time;

/// A call [`Clock::after`] arranged.
pub trait Timer: Send {
    /// Stops the call, unless it runs already.
    fn stop(&self);
}

/// The time a manager's channels go by.
pub trait Clock: Send + Sync + 'static {
    /// The time now, in nanoseconds since 1970.
    fn now(&self) -> i64;
    /// Calls `f` once `d` nanoseconds have passed, never on the caller's thread.
    fn after(&self, d: Time, f: Box<dyn FnOnce() + Send>) -> Box<dyn Timer>;
}

/// The wall clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct WallClock;

struct WallTimer(std::sync::Mutex<Option<akio::timer::SendTimer>>);

impl Timer for WallTimer {
    fn stop(&self) {
        let t = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(t) = t {
            t.cancel();
        }
    }
}

impl Clock for WallClock {
    fn now(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
    }

    fn after(&self, d: Time, f: Box<dyn FnOnce() + Send>) -> Box<dyn Timer> {
        let d = Duration::from_nanos(u64::try_from(d).unwrap_or(0));
        let t = match akio::timer::after_send(d, f) {
            Ok(t) => Some(t),
            Err(e) => {
                // Only past akio's bound of pending timers (a million): the call is dropped.
                akit_observe::warn!(Server, "channels: a timer was refused: {e}");
                None
            }
        };
        Box::new(WallTimer(std::sync::Mutex::new(t)))
    }
}
