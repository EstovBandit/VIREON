//! `VICTORY_UAV_DEFER=1` (VIREON; off by default): the title's full waits for shader writes (its
//! pipeline syncs and its barriers that wait for every resource) are recorded at the next work of
//! the list, not where the title put them, and left out where that work is a compute dispatch
//! that provably touches nothing written since the last wait recorded.
//!
//! Why: every console pipeline sync and every barrier on a buffer becomes a UAV barrier on every
//! resource on the host, and on NVIDIA one of those drains the card: no later dispatch starts
//! until every earlier one has finished. The 2026-12-02 gameplay log had the card the limit (22
//! to 42 ms of the game's own lists a frame at 540p, its queue never empty) with thousands of
//! dispatches and indirect executions a frame. A chain of compute passes that write different
//! resources loses its overlap at each such wait.
//!
//! How, and what keeps it correct:
//! - Only in lists whose calls are written down and made by our threads (`list::thin`), where
//!   every call between a wait and the next work goes through one loop that sees it.
//! - A wait only marks the list pending. Any call that does work other than a direct compute
//!   dispatch (a draw, an indirect execution, a copy, a clear, a resolve, a query, a barrier with
//!   transitions, the end of the written-down calls) records the pending wait first, as before,
//!   and from then on nothing is known of what was written: the next wait is recorded too.
//! - A direct dispatch decides before anything of it is recorded (its bindings may record
//!   copies, which touch only the dispatch's own resources, part of what it touches): the wait
//!   is left out only if what the dispatch reads and writes is known
//!   (`draw::State::barstat_access`: its tables, root views and counters; anything placed by
//!   address, indexed dynamically, aliased or not understood is unknown) and nothing of it was
//!   written since the last recorded wait by the dispatches recorded since (read after write,
//!   write after write and write after read all count).
//! - Work of ours recorded after a dispatch (the light estimate's passes, depth twins made
//!   again) is not followed: after it nothing is known, and the next wait is recorded.
//!
//! What can still go wrong is a dispatch whose touched set the bindings misstate. It is a switch
//! for measured runs, with its counters on the frame account's line.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::barstat::{Access, Key};

/// `VICTORY_UAV_DEFER=1`.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_UAV_DEFER"))
}

thread_local! {
    /// While this thread makes a written-down list (`list::thin`).
    static ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the waits of the list this thread makes now are deferred.
pub(crate) fn active() -> bool {
    on() && ACTIVE.get()
}

/// Marks this thread as making a written-down list until dropped.
pub(crate) struct Making(bool);

impl Making {
    pub(crate) fn enter() -> Making {
        Making(ACTIVE.replace(true))
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

/// Since the last frame account: waits deferred, left out at a dispatch, recorded at a dispatch
/// (a conflict or something unknown), recorded before other work.
pub(crate) static STATS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The counters as a line of the frame account, `None` if nothing was deferred.
pub(crate) fn line(frames: f64) -> Option<String> {
    let v: [u64; 4] = std::array::from_fn(|i| STATS[i].swap(0, Relaxed));
    if v[0] == 0 {
        return None;
    }
    let per = |n: u64| n as f64 / frames;
    Some(format!(
        "deferred GPU waits per frame (VIREON; VICTORY_UAV_DEFER=1): {:.0} of the title's full waits deferred; {:.0} left out \
         (the next dispatch touched nothing written since the last), {:.0} recorded at a dispatch, {:.0} recorded before other work",
        per(v[0]),
        per(v[1]),
        per(v[2]),
        per(v[3])
    ))
}

/// One list's deferred wait, and what the dispatches since the last recorded wait touched.
#[derive(Default)]
pub(crate) struct Defer {
    pending: bool,
    since: Vec<(Key, bool)>,
    /// Every work since the last recorded wait was a dispatch whose touched set is in `since`
    /// (a list starts not knowing what ran before it).
    known: bool,
}

/// Past this many touched keys the set is not followed any more.
const MOST: usize = 512;

impl Defer {
    /// The title waits for every earlier shader write.
    pub(crate) fn wait(&mut self) {
        self.pending = true;
        STATS[0].fetch_add(1, Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> bool {
        self.pending
    }

    /// A direct dispatch touching `access` (`None`: not known) is about to be recorded: whether
    /// the pending wait is recorded before it (`false`: none pending, or left out).
    pub(crate) fn at_dispatch(&mut self, access: Option<&Access>) -> bool {
        if !self.pending {
            return false;
        }
        self.pending = false;
        let clear = self.known
            && access.is_some_and(|a| !a.0.iter().any(|&(k, w)| self.since.iter().any(|&(p, pw)| (w || pw) && k.overlaps(p))));
        if clear {
            STATS[1].fetch_add(1, Relaxed);
            return false;
        }
        STATS[2].fetch_add(1, Relaxed);
        self.recorded();
        true
    }

    /// The dispatch was recorded, touching `access`; `more`: work of ours was recorded after it.
    pub(crate) fn after_dispatch(&mut self, access: Option<Access>, more: bool) {
        match access {
            Some(a) if !more && self.known => {
                for (k, w) in a.0 {
                    match self.since.iter_mut().find(|(p, _)| *p == k) {
                        Some(p) => p.1 |= w,
                        None => self.since.push((k, w)),
                    }
                }
                if self.since.len() > MOST {
                    self.unknown();
                }
            }
            _ => self.unknown(),
        }
    }

    /// Work other than a direct dispatch is about to be recorded: whether the pending wait is
    /// recorded before it. Nothing is known after it.
    pub(crate) fn other_work(&mut self) -> bool {
        let pending = std::mem::take(&mut self.pending);
        if pending {
            STATS[3].fetch_add(1, Relaxed);
        }
        self.unknown();
        pending
    }

    /// A wait was recorded: everything before it is done before what follows.
    fn recorded(&mut self) {
        self.since.clear();
        self.known = true;
    }

    fn unknown(&mut self) {
        self.since.clear();
        self.known = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touches(keys: &[(u64, u64, bool)]) -> Access {
        let mut a = Access::default();
        for &(at, len, w) in keys {
            a.range(at, len, w);
        }
        a
    }

    /// A chain of dispatches on separate buffers, each behind a wait: after the first recorded
    /// wait, the others are left out; a dispatch that reads what an earlier one wrote gets its
    /// wait; anything unknown or other work records it.
    #[test]
    fn only_provably_needless_waits_are_left_out() {
        let mut d = Defer::default();
        // A list starts not knowing what ran before: the first wait is recorded.
        d.wait();
        let a = touches(&[(0x1000, 0x100, true)]);
        assert!(d.at_dispatch(Some(&a)));
        d.after_dispatch(Some(a), false);
        // Another buffer: left out.
        d.wait();
        let b = touches(&[(0x2000, 0x100, true), (0x3000, 0x10, false)]);
        assert!(!d.at_dispatch(Some(&b)));
        d.after_dispatch(Some(b), false);
        // Reads what the first wrote: recorded.
        d.wait();
        let c = touches(&[(0x1080, 0x10, false)]);
        assert!(d.at_dispatch(Some(&c)));
        d.after_dispatch(Some(c), false);
        // Writes what the last only read (write after read): recorded.
        d.wait();
        let e = touches(&[(0x1080, 0x4, true)]);
        assert!(d.at_dispatch(Some(&e)));
        d.after_dispatch(Some(e), false);
        // Both only read one range: left out.
        d.wait();
        let f = touches(&[(0x5000, 0x10, false)]);
        assert!(!d.at_dispatch(Some(&f)));
        d.after_dispatch(Some(f), false);
        d.wait();
        let g = touches(&[(0x5000, 0x10, false)]);
        assert!(!d.at_dispatch(Some(&g)));
        d.after_dispatch(Some(g), false);
        // Unknown touched set: recorded, and nothing known after it.
        d.wait();
        assert!(d.at_dispatch(None));
        d.after_dispatch(None, false);
        d.wait();
        assert!(d.at_dispatch(Some(&touches(&[(0x9000, 1, true)]))), "after an unknown dispatch");
        d.after_dispatch(Some(touches(&[(0x9000, 1, true)])), false);
        // Work of ours after a dispatch: nothing known after it.
        d.wait();
        assert!(!d.at_dispatch(Some(&touches(&[(0xa000, 1, true)]))));
        d.after_dispatch(Some(touches(&[(0xa000, 1, true)])), true);
        d.wait();
        assert!(d.at_dispatch(Some(&touches(&[(0xb000, 1, true)]))), "after work of ours");
    }

    /// Other work records a pending wait before it, and after it nothing is known.
    #[test]
    fn other_work_records_the_wait_first() {
        let mut d = Defer::default();
        assert!(!d.other_work(), "nothing pending");
        d.wait();
        d.wait();
        assert!(d.other_work(), "two waits are one");
        assert!(!d.pending());
        d.wait();
        assert!(d.at_dispatch(Some(&touches(&[(0x1000, 1, false)]))), "nothing known after other work");
    }

    #[test]
    fn textures_conflict_by_resource() {
        let mut d = Defer::default();
        d.wait();
        let mut a = Access::default();
        a.0.push((Key::Texture(7), true));
        assert!(d.at_dispatch(Some(&a)));
        d.after_dispatch(Some(a), false);
        d.wait();
        let mut b = Access::default();
        b.0.push((Key::Texture(8), true));
        assert!(!d.at_dispatch(Some(&b)));
        d.after_dispatch(Some(b), false);
        d.wait();
        let mut c = Access::default();
        c.0.push((Key::Texture(7), false));
        assert!(d.at_dispatch(Some(&c)));
    }
}
