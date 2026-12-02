//! The title-memory work that extends the frame (VIREON, review 2026-12-03): the time the
//! thread that holds the submission lock spends in a memory phase while the card has nothing
//! of ours queued.
//!
//! Why this and not the buckets: the frame account adds up the submitting thread's phases
//! (refreshes, card steps, asking the write watch, waits for flights, copy-back), and they
//! overlap with the card's own work and with each other. A run had 12.9 ms of buffer copies
//! "preparing" in a 37.2 ms frame and the card idle 4.2 ms behind the submitting thread; which
//! of those milliseconds made the frame longer cannot be read from the sums. Memory work done
//! while the card is busy with earlier lists is hidden behind it. Memory work done while the
//! card has nothing queued is on the critical path: the card waits for it. That is what the
//! target of under 1 ms at p95 is measured on.
//!
//! The card clock (`host.rs` `card_clock_watch`) notes when the card reached our last signal
//! with nothing newer sent, and the next send ends that stretch; the submitting thread marks
//! its work and names its phases (`submit`'s `next`). Both arrive here as events with a time
//! (`change`, `phase`), and each interval is binned by the phase that ran in it.
//!
//! Each present takes the frame's memory-critical microseconds (`frame`): a column of the frame
//! CSV (`mem_crit_ms`), and a per-window line with p50, p95 and the worst frame, and which
//! phase the time went to.

use std::sync::Mutex;

/// The submission's phases, as `submit` names them (after "submit: "), and whether each is
/// title-memory work.
pub(crate) const PHASES: [(&str, bool); 18] = [
    ("the submission lock", false),
    ("upscaling bookkeeping", false),
    ("steps given to the card", true),
    ("waiting for flights it reads from", true),
    ("the sweep", true),
    ("gathering what to ask about", true),
    ("asking the write watch", true),
    ("title bytes under flights' writes", true),
    ("refreshes ahead of writes", true),
    ("the lists' steps", true),
    ("the last refreshes", true),
    ("snapshots", true),
    ("copies in the card's memory", true),
    ("waiting for the heaps' records", false),
    ("sending", false),
    ("noting what is in the air", false),
    ("copying back", true),
    ("other", false),
];

const OTHER: usize = PHASES.len() - 1;

/// The index in [`PHASES`] of a phase named `name` (with or without "submit: ").
pub(crate) fn phase_index(name: &str) -> usize {
    let name = name.strip_prefix("submit: ").unwrap_or(name);
    PHASES.iter().position(|(n, _)| *n == name).unwrap_or(OTHER)
}

/// What the clock is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// The card had nothing of ours queued from now (`true`) or got work (`false`).
    Empty(bool),
    /// The submitting thread starts (`true`) or stops working.
    Work(bool),
    /// The submitting thread enters phase [`PHASES`]`[i]`.
    Phase(usize),
    /// A present: the frame ends.
    Frame,
}

/// The clock: the state now, and the microseconds binned since the last frame and window.
#[derive(Debug)]
pub(crate) struct Clock {
    last: u64,
    empty: bool,
    working: bool,
    phase: usize,
    /// Memory-critical microseconds of the frame so far.
    frame: u64,
    /// Since the last window line: memory-critical microseconds by phase, all of them, and
    /// each frame's memory-critical microseconds.
    by_phase: [u64; PHASES.len()],
    frames: Vec<u32>,
}

impl Clock {
    pub(crate) const fn new() -> Clock {
        Clock { last: 0, empty: false, working: false, phase: OTHER, frame: 0, by_phase: [0; PHASES.len()], frames: Vec::new() }
    }

    /// Bins the time from the last event to `now`.
    fn advance(&mut self, now: u64) {
        let dt = now.saturating_sub(self.last);
        self.last = now;
        if self.empty && self.working && PHASES[self.phase].1 {
            self.frame += dt;
            self.by_phase[self.phase] += dt;
        }
    }

    /// `event` at `now` (microseconds). A frame's end returns its memory-critical microseconds.
    pub(crate) fn event(&mut self, now: u64, event: Event) -> Option<u64> {
        self.advance(now);
        match event {
            Event::Empty(on) => self.empty = on,
            Event::Work(on) => {
                self.working = on;
                if !on {
                    self.phase = OTHER;
                }
            }
            Event::Phase(i) => self.phase = i.min(OTHER),
            Event::Frame => {
                let us = std::mem::take(&mut self.frame);
                if self.frames.len() < 1 << 16 {
                    self.frames.push(u32::try_from(us).unwrap_or(u32::MAX));
                }
                return Some(us);
            }
        }
        None
    }

    /// The window so far, taken: each frame's microseconds, and the bins by phase.
    pub(crate) fn take_window(&mut self) -> (Vec<u32>, [u64; PHASES.len()]) {
        (std::mem::take(&mut self.frames), std::mem::take(&mut self.by_phase))
    }
}

/// The window's line: frames' memory-critical milliseconds at p50, p95 and the worst, and the
/// phases they went to (per frame). `None` without frames.
pub(crate) fn window_line(frames: &[u32], by_phase: &[u64; PHASES.len()]) -> Option<String> {
    if frames.is_empty() {
        return None;
    }
    let mut sorted = frames.to_vec();
    sorted.sort_unstable();
    let at = |q: f64| f64::from(sorted[((sorted.len() - 1) as f64 * q).round() as usize]) / 1000.0;
    let n = frames.len() as f64;
    let mut phases: Vec<(usize, u64)> = by_phase.iter().copied().enumerate().filter(|&(_, us)| us != 0).collect();
    phases.sort_by_key(|p| std::cmp::Reverse(p.1));
    let phases: Vec<String> = phases.iter().take(6).map(|&(i, us)| format!("{} {:.2}", PHASES[i].0, us as f64 / 1000.0 / n)).collect();
    Some(format!(
        "memory on the critical path (VIREON: memory phases of the submitting thread while the card had nothing of ours \
         queued), per frame over {} frames: p50 {:.2} ms, p95 {:.2} ms, worst {:.2} ms; frames over 1 ms {:.1}%; by phase (ms \
         per frame): {}",
        frames.len(),
        at(0.5),
        at(0.95),
        f64::from(*sorted.last().expect("frames")) / 1000.0,
        100.0 * frames.iter().filter(|&&us| us > 1000).count() as f64 / n,
        if phases.is_empty() { "none".to_owned() } else { phases.join(", ") }
    ))
}

static CLOCK: Mutex<Clock> = Mutex::new(Clock::new());

/// Whether the card has nothing of ours queued and the submitting thread works: what is done
/// now is on the frame's critical path (read without the lock, by the refreshes).
static WAITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the card waits for the submitting thread now ([`WAITING`]).
pub(crate) fn card_waiting() -> bool {
    WAITING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Tells the clock `event` now.
pub(crate) fn event(event: Event) -> Option<u64> {
    let now = super::now_us();
    let mut clock = CLOCK.lock().unwrap_or_else(|e| e.into_inner());
    let out = clock.event(now, event);
    WAITING.store(clock.empty && clock.working, std::sync::atomic::Ordering::Relaxed);
    out
}

/// The submitting thread enters the phase named `name`.
pub(crate) fn phase(name: &str) {
    event(Event::Phase(phase_index(name)));
}

/// A present: the frame's memory-critical milliseconds.
pub(crate) fn frame_ms() -> f64 {
    event(Event::Frame).unwrap_or(0) as f64 / 1000.0
}

/// The line for the frame account, the window taken.
pub(crate) fn line() -> Option<String> {
    let (frames, by_phase) = CLOCK.lock().unwrap_or_else(|e| e.into_inner()).take_window();
    window_line(&frames, &by_phase)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(events: &[(u64, Event)]) -> (Clock, Vec<u64>) {
        let mut c = Clock::new();
        let mut frames = Vec::new();
        for &(t, e) in events {
            if let Some(us) = c.event(t, e) {
                frames.push(us);
            }
        }
        (c, frames)
    }

    /// Memory work while the card is busy is hidden; while it is empty it counts, by phase;
    /// other work while it is empty does not; idle time with the thread not working does not.
    #[test]
    fn only_memory_work_while_the_card_waits_counts() {
        let refresh = phase_index("submit: the lists' steps");
        let sending = phase_index("submit: sending");
        let asking = phase_index("asking the write watch");
        assert!(PHASES[refresh].1 && PHASES[asking].1 && !PHASES[sending].1);
        let (mut c, frames) = run(&[
            (0, Event::Work(true)),
            (0, Event::Phase(refresh)),
            // The card busy: hidden.
            (100, Event::Empty(true)),
            // 100..400 memory while empty: 300.
            (400, Event::Phase(sending)),
            // 400..500 sending while empty: not memory.
            (500, Event::Empty(false)),
            (500, Event::Phase(asking)),
            // 500..700 asking with the card busy: hidden.
            (700, Event::Empty(true)),
            // 700..750 asking while empty: 50.
            (750, Event::Work(false)),
            // 750..900 the thread not working: not counted.
            (900, Event::Frame),
            (900, Event::Work(true)),
            (900, Event::Phase(asking)),
            (1000, Event::Frame),
        ]);
        assert_eq!(frames, vec![350, 100]);
        let (per_frame, by_phase) = c.take_window();
        assert_eq!(per_frame, vec![350, 100]);
        assert_eq!(by_phase[refresh], 300);
        assert_eq!(by_phase[asking], 150);
        assert_eq!(by_phase.iter().sum::<u64>(), 450);
    }

    #[test]
    fn the_window_line_gives_percentiles_and_phases() {
        let mut by_phase = [0u64; PHASES.len()];
        by_phase[phase_index("snapshots")] = 2_000;
        let frames: Vec<u32> = (1..=100).map(|i| i * 20).collect();
        let line = window_line(&frames, &by_phase).unwrap();
        assert!(line.contains("p50 1.02 ms") && line.contains("p95 1.90 ms") && line.contains("worst 2.00 ms"), "{line}");
        assert!(line.contains("frames over 1 ms 50.0%"), "{line}");
        assert!(line.contains("snapshots 0.02"), "{line}");
        assert!(window_line(&[], &by_phase).is_none());
    }

    #[test]
    fn unknown_phases_are_not_memory() {
        assert_eq!(phase_index("submit: something new"), OTHER);
        assert!(!PHASES[OTHER].1);
    }
}
