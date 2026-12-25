//! How far a long piece of work is, and how to stop it from another thread.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::Duration;

/// Shared by the thread that works and the one that shows it. The work tells
/// it often how far it is, and is told there whether to go on.
pub struct Progress {
    stopped: AtomicBool,
    held: AtomicBool,
    at: Mutex<At>,
}

struct At {
    /// The step that the work is in.
    step: &'static str,
    /// Where the work started, as a part of the whole. More than 0 if some
    /// of it was already there.
    start: f32,
    /// The part of the whole that the current steps are of, as from and to.
    within: [f32; 2],
    /// The part of that which the current step is.
    span: [f32; 2],
    /// How much of the step is done.
    part: f32,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            stopped: AtomicBool::new(false),
            held: AtomicBool::new(false),
            at: Mutex::new(At {
                step: "waiting",
                start: 0.0,
                within: [0.0, 1.0],
                span: [0.0, 1.0],
                part: 0.0,
            }),
        }
    }
}

impl Progress {
    fn at(&self) -> std::sync::MutexGuard<'_, At> {
        self.at.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes the work end with an error at the next chance.
    pub fn stop(&self) {
        self.stopped.store(true, Relaxed);
    }
    pub fn stopped(&self) -> bool {
        self.stopped.load(Relaxed)
    }
    /// Makes the work wait until it is no longer held.
    pub fn hold(&self, held: bool) {
        self.held.store(held, Relaxed);
    }

    /// The work before this part of the whole was already done.
    pub fn start_at(&self, start: f32) {
        self.at().start = start;
    }
    /// The steps that follow make up this part of the whole.
    pub fn within(&self, from: f32, to: f32) {
        self.at().within = [from, to];
    }
    /// Begins a step, which is this part of what `within` said.
    pub fn step(&self, name: &'static str, from: f32, to: f32) -> Result<(), String> {
        {
            let mut at = self.at();
            (at.step, at.span, at.part) = (name, [from, to], 0.0);
        }
        self.go_on()
    }
    /// So much of the step is done, from 0 to 1. An error if the work is to
    /// stop.
    pub fn reached(&self, part: f32) -> Result<(), String> {
        self.at().part = part.clamp(0.0, 1.0);
        self.go_on()
    }
    fn go_on(&self) -> Result<(), String> {
        while self.held.load(Relaxed) && !self.stopped() {
            std::thread::sleep(Duration::from_millis(5));
        }
        if self.stopped() {
            return Err("stopped".into());
        }
        Ok(())
    }

    /// The step the work is in, and how much of all the work is done, from 0
    /// to 1.
    pub fn now(&self) -> (&'static str, f32) {
        let at = self.at();
        let inside = |[from, to]: [f32; 2], part: f32| from + (to - from) * part;
        let whole = inside(at.within, inside(at.span, at.part));
        let done = (whole - at.start) / (1.0 - at.start).max(1e-6);
        (at.step, done.clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_parts_of_the_whole() {
        let progress = Progress::default();
        assert_eq!(progress.now(), ("waiting", 0.0));
        progress.within(0.5, 1.0);
        progress.step("second half", 0.5, 1.0).unwrap();
        progress.reached(0.5).unwrap();
        assert_eq!(progress.now(), ("second half", 0.875));
        // With the first half already there.
        progress.start_at(0.5);
        assert_eq!(progress.now(), ("second half", 0.75));
    }

    #[test]
    fn stopped_work_gets_an_error_even_when_held() {
        let progress = Progress::default();
        progress.hold(true);
        progress.stop();
        assert!(progress.reached(0.5).is_err());
        assert!(progress.step("next", 0.0, 1.0).is_err());
    }
}
