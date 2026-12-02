//! How busy this computer is right now, for deciding how hard the speech model may push it.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use sysinfo::System;

/// A reading taken sooner than this after the mark is too coarse to mean anything…
const SHORTEST: Duration = Duration::from_millis(250);
/// …and one taken later than this is no longer about now.
const LONGEST: Duration = Duration::from_secs(10);

/// Measures how much of the processor is in use between a mark and a reading.
#[derive(Default)]
pub struct Load {
    marked: Mutex<Option<(Instant, System)>>,
}

impl Load {
    /// Start watching: what the computer does from now on is what [`Load::busy_cores`] reports.
    pub fn mark(&self) {
        let mut system = System::new();
        system.refresh_cpu_usage();
        *self.marked.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), system));
    }

    /// How many cores' worth of work the whole computer has been doing since the mark: 1.5 is
    /// one core flat out and another half the time. `None` if there was no mark, or it was too
    /// recent or too long ago to say. A mark is good for one reading.
    pub fn busy_cores(&self) -> Option<f32> {
        let (at, mut system) = self
            .marked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        if !(SHORTEST..=LONGEST).contains(&at.elapsed()) {
            return None;
        }
        system.refresh_cpu_usage();
        let cores = system.cpus().len();
        // A share of all the cores together, in percent.
        let used = system.global_cpu_usage();
        (cores > 0 && used.is_finite()).then(|| (used / 100.0 * cores as f32).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn nothing_is_claimed_without_a_long_enough_look() {
        let load = Load::default();
        assert_eq!(load.busy_cores(), None, "never marked");
        load.mark();
        assert_eq!(load.busy_cores(), None, "marked an instant ago");
        assert_eq!(
            load.busy_cores(),
            None,
            "and a mark is good for one reading"
        );
    }

    #[test]
    fn work_going_on_is_seen() {
        let stop = Arc::new(AtomicBool::new(false));
        let spinning = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            })
        };
        let load = Load::default();
        load.mark();
        std::thread::sleep(Duration::from_millis(400));
        let busy = load.busy_cores();
        stop.store(true, Ordering::Relaxed);
        spinning.join().unwrap();

        let busy = busy.expect("long enough to tell");
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
        // One thread did nothing but spin, whatever else this machine was up to.
        assert!(busy > 0.5, "{busy}");
        assert!(busy <= cores * 1.05 + 0.5, "{busy} of {cores}");
    }
}
