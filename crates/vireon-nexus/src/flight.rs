//! One make per key at a time ("single flight"): a thread that wants what another thread is
//! already making waits for that result instead of making it again.
//!
//! Why: at world entry the 2026-12-01 RTX 3080 log has the same pipeline compiled by two
//! and four list threads at once (`pipeline library: made [mesh d4111a6e…]` four times in
//! 1 ms; `[mesh b7a81f5b…, pixel 43e24028…-mask]` twice at 95 and 97 ms). A pipeline's library
//! name is the hash of its whole description (`victory-gpu` `pipeline::library::name`), so
//! threads asking for one name ask for one pipeline: the duplicates are compiler time and
//! compiler memory spent while the submitting thread competes for the same cores.
//!
//! A follower gets the leader's value; if the leader failed (or panicked), the follower makes
//! the value itself, as it would have without this.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};

struct Slot<V> {
    /// `None` while the leader works; `Some(None)` if it failed.
    done: Mutex<Option<Option<V>>>,
    ready: Condvar,
}

/// Keys being made now and where their result will be.
pub struct SingleFlight<V> {
    making: Mutex<HashMap<String, Arc<Slot<V>>>>,
}

impl<V> Default for SingleFlight<V> {
    fn default() -> Self {
        SingleFlight { making: Mutex::new(HashMap::new()) }
    }
}

/// Clears the leader's slot, also when `make` panics.
struct Leading<'a, V> {
    flight: &'a SingleFlight<V>,
    key: &'a str,
    slot: Arc<Slot<V>>,
    value: Option<V>,
}

impl<V> Drop for Leading<'_, V> {
    fn drop(&mut self) {
        self.flight.making.lock().unwrap_or_else(|e| e.into_inner()).remove(self.key);
        *self.slot.done.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.value.take());
        self.slot.ready.notify_all();
    }
}

/// How a call to [`SingleFlight::run`] went, for counting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    /// This thread made it.
    Made,
    /// Another thread made it; this one waited.
    Shared,
    /// Another thread failed; this one made it after waiting.
    MadeAfterFailure,
}

impl<V: Clone> SingleFlight<V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// `make` for `key`, unless another thread is making `key` now: then its value.
    pub fn run<E>(&self, key: &str, make: impl FnOnce() -> Result<V, E>) -> (Result<V, E>, Took) {
        let (slot, leader) = {
            let mut making = self.making.lock().unwrap_or_else(|e| e.into_inner());
            match making.get(key) {
                Some(slot) => (slot.clone(), false),
                None => {
                    let slot = Arc::new(Slot { done: Mutex::new(None), ready: Condvar::new() });
                    making.insert(key.to_owned(), slot.clone());
                    (slot, true)
                }
            }
        };
        if leader {
            let mut lead = Leading { flight: self, key, slot, value: None };
            let made = make();
            if let Ok(v) = &made {
                lead.value = Some(v.clone());
            }
            drop(lead);
            return (made, Took::Made);
        }
        let mut done = slot.done.lock().unwrap_or_else(|e| e.into_inner());
        while done.is_none() {
            done = slot.ready.wait(done).unwrap_or_else(|e| e.into_inner());
        }
        match done.as_ref().and_then(Option::as_ref) {
            Some(v) => (Ok(v.clone()), Took::Shared),
            None => {
                drop(done);
                (make(), Took::MadeAfterFailure)
            }
        }
    }

    /// Keys being made now.
    pub fn in_flight(&self) -> usize {
        self.making.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    #[test]
    fn threads_asking_for_one_key_make_it_once() {
        let flight = Arc::new(SingleFlight::<u64>::new());
        let made = Arc::new(AtomicU32::new(0));
        let start = Arc::new(Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (flight, made, start) = (flight.clone(), made.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    flight.run("pipeline", || {
                        made.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(100));
                        Ok::<_, ()>(42)
                    })
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(results.iter().all(|(r, _)| *r == Ok(42)));
        // Every thread arrived within the 100 ms the first one took: one make.
        assert_eq!(made.load(Ordering::SeqCst), 1);
        assert_eq!(results.iter().filter(|(_, t)| *t == Took::Made).count(), 1);
        assert_eq!(flight.in_flight(), 0);
    }

    #[test]
    fn other_keys_are_not_held_up() {
        let flight = Arc::new(SingleFlight::<u32>::new());
        let f = flight.clone();
        let slow = std::thread::spawn(move || {
            f.run("slow", || {
                std::thread::sleep(Duration::from_millis(300));
                Ok::<_, ()>(1)
            })
        });
        std::thread::sleep(Duration::from_millis(20));
        let began = std::time::Instant::now();
        assert_eq!(flight.run("fast", || Ok::<_, ()>(2)), (Ok(2), Took::Made));
        assert!(began.elapsed() < Duration::from_millis(200));
        assert_eq!(slow.join().unwrap().0, Ok(1));
    }

    #[test]
    fn a_failed_leader_lets_the_followers_make_it_themselves() {
        let flight = Arc::new(SingleFlight::<u32>::new());
        let start = Arc::new(Barrier::new(2));
        let (f, s) = (flight.clone(), start.clone());
        let leader = std::thread::spawn(move || {
            f.run("x", || {
                s.wait();
                std::thread::sleep(Duration::from_millis(100));
                Err::<u32, &str>("out of memory")
            })
        });
        start.wait();
        std::thread::sleep(Duration::from_millis(10));
        let (got, took) = flight.run("x", || Ok::<_, &str>(7));
        assert_eq!((got, took), (Ok(7), Took::MadeAfterFailure));
        assert_eq!(leader.join().unwrap().0, Err("out of memory"));
    }

    #[test]
    fn a_panicking_leader_does_not_strand_its_followers() {
        let flight = Arc::new(SingleFlight::<u32>::new());
        let start = Arc::new(Barrier::new(2));
        let (f, s) = (flight.clone(), start.clone());
        let leader = std::thread::spawn(move || {
            f.run("p", || -> Result<u32, ()> {
                s.wait();
                std::thread::sleep(Duration::from_millis(50));
                panic!("driver blew up")
            })
        });
        start.wait();
        std::thread::sleep(Duration::from_millis(10));
        assert_eq!(flight.run("p", || Ok::<_, ()>(3)), (Ok(3), Took::MadeAfterFailure));
        assert!(leader.join().is_err());
        assert_eq!(flight.in_flight(), 0);
    }
}
