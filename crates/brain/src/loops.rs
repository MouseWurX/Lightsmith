// The brain's own background work (the routines' minute look, the engine keeper's hourly look, the runs they start),
// kept in one place so it all stops when the brain stops. Nothing here starts by itself: Brain::start_groups starts the
// loops of the cut-over groups bob-core runs (off by default), and Brain::stop ends them.
//
// A loop sleeps on `Loops::sleep`, which wakes at once when the brain stops; `Loops::stop` then waits for every
// thread it started to end. Work that waits on something else (a brain's reply, a download) reads `quit_flag`, so a
// stop reaches it too.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Loops {
    quit: Mutex<bool>,
    cv: Condvar,
    flag: Arc<AtomicBool>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Loops {
    /// Whether the brain is stopping.
    pub fn quitting(&self) -> bool {
        *self.quit.lock().unwrap()
    }

    /// The stop as a flag, for calls that look at one while they wait (a brain's streamed reply).
    pub fn quit_flag(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }

    /// Sleeps for `d`, or less when the brain stops. False once it is stopping.
    pub fn sleep(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        let mut q = self.quit.lock().unwrap();
        while !*q {
            let now = Instant::now();
            if now >= end {
                return true;
            }
            q = self.cv.wait_timeout(q, end - now).unwrap().0;
        }
        false
    }

    /// Starts a thread the brain waits for when it stops. Finished threads are let go as new ones start.
    pub fn spawn(&self, name: &str, f: impl FnOnce() + Send + 'static) {
        if self.quitting() {
            return;
        }
        let Ok(h) = std::thread::Builder::new().name(name.into()).spawn(f) else { return };
        let mut t = self.threads.lock().unwrap();
        t.retain(|h| !h.is_finished());
        t.push(h);
    }

    /// How many of its threads are still running.
    pub fn running(&self) -> usize {
        self.threads.lock().unwrap().iter().filter(|h| !h.is_finished()).count()
    }

    /// Stops every loop and waits for its threads to end. Threads started while it waits are waited for too.
    pub fn stop(&self) {
        *self.quit.lock().unwrap() = true;
        self.flag.store(true, Ordering::SeqCst);
        self.cv.notify_all();
        loop {
            let list: Vec<JoinHandle<()>> = std::mem::take(&mut *self.threads.lock().unwrap());
            if list.is_empty() {
                return;
            }
            let me = std::thread::current().id();
            for h in list {
                if h.thread().id() != me {
                    let _ = h.join();
                }
            }
        }
    }
}

/// A stop that one piece of work can be given (a routine's run: Stop, switching it off, removing it), on top of the
/// brain's own stop.
pub struct Halt {
    stopped: Mutex<bool>,
    cv: Condvar,
    flag: Arc<AtomicBool>,
    loops: Arc<Loops>,
}

impl Halt {
    pub fn new(loops: Arc<Loops>) -> Arc<Halt> {
        Arc::new(Halt { stopped: Mutex::new(false), cv: Condvar::new(), flag: Arc::new(AtomicBool::new(false)), loops })
    }
    /// ac.abort(): this work is stopped.
    pub fn abort(&self) {
        *self.stopped.lock().unwrap() = true;
        self.flag.store(true, Ordering::SeqCst);
        self.cv.notify_all();
    }
    /// signal.aborted.
    pub fn aborted(&self) -> bool {
        *self.stopped.lock().unwrap()
    }
    /// The brain is stopping (Bob closing, as Node's process ending).
    pub fn quitting(&self) -> bool {
        self.loops.quitting()
    }
    /// Either stop, as one flag a streamed reply looks at.
    pub fn any_flag(&self) -> Arc<AtomicBool> {
        let f = Arc::new(AtomicBool::new(false));
        let (mine, quit, out) = (self.flag.clone(), self.loops.quit_flag(), f.clone());
        // The reply's flag follows both; a small watcher thread ends with the work (when `out` is the only one left).
        std::thread::spawn(move || loop {
            if mine.load(Ordering::SeqCst) || quit.load(Ordering::SeqCst) {
                out.store(true, Ordering::SeqCst);
                return;
            }
            if Arc::strong_count(&out) == 1 {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        });
        f
    }
    /// Sleeps for `d`, waking at once on either stop.
    pub fn sleep(&self, d: Duration) {
        let end = Instant::now() + d;
        let mut s = self.stopped.lock().unwrap();
        while !*s && !self.loops.quitting() {
            let now = Instant::now();
            if now >= end {
                return;
            }
            // Short waits, so the brain's stop (another lock) is seen soon.
            s = self.cv.wait_timeout(s, (end - now).min(Duration::from_millis(100))).unwrap().0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_wakes_sleepers_and_waits_for_them() {
        let l = Arc::new(Loops::default());
        let l2 = l.clone();
        let done = Arc::new(AtomicBool::new(false));
        let d2 = done.clone();
        l.spawn("t", move || {
            while l2.sleep(Duration::from_secs(60)) {}
            d2.store(true, Ordering::SeqCst);
        });
        assert_eq!(l.running(), 1);
        let t0 = Instant::now();
        l.stop();
        assert!(done.load(Ordering::SeqCst));
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert_eq!(l.running(), 0);
        assert!(!l.sleep(Duration::from_secs(1)));
        // Nothing new starts once stopped.
        l.spawn("late", || {});
        assert_eq!(l.running(), 0);
    }

    #[test]
    fn a_halt_wakes_on_its_own_stop_or_the_brains() {
        let l = Arc::new(Loops::default());
        let h = Halt::new(l.clone());
        let f = h.any_flag();
        let h2 = h.clone();
        let t = std::thread::spawn(move || h2.sleep(Duration::from_secs(60)));
        h.abort();
        t.join().unwrap();
        assert!(h.aborted() && !h.quitting());
        let t0 = Instant::now();
        while !f.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(f.load(Ordering::SeqCst));
        let h = Halt::new(l.clone());
        l.stop();
        h.sleep(Duration::from_secs(60));
        assert!(h.quitting() && !h.aborted());
    }
}
