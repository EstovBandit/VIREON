//! What the card holds newer than the CPU side of one host copy, and when it must come back
//! (audit 3.6, U2: "ownership by class, then by fault").
//!
//! Today every piece a compare flags is fetched and merged after its flight lands, whoever
//! reads it. The ledger instead keeps such bytes **owed**, in 4 KiB sub-pages, and says:
//!
//! - [`Ledger::landing`]: what to land now. All that is owed while the copy is
//!   [`ReadClass::Eager`] (read often: landing ahead is cheaper than a fault per page per
//!   frame, upstream PR 3118's loss), except sub-pages a flight already queued will overwrite
//!   whole: that version can never be the one a correctly synchronised reader sees, so it is
//!   never copied. Nothing while the copy is [`ReadClass::Lazy`].
//! - [`Ledger::before_cpu_access`]: what to land before a CPU access goes on. The runtime
//!   calls it from the fault handler for the title's code, and **before** every reader of its
//!   own (`host::read`, `read_into`, `copy_mapped`, `read_there`: `safecopy` turns a fault
//!   into "not mapped", audit 3.5 point 1) and before any host call it passes the memory to
//!   (`WriteFile`, sockets: the kernel does not fault, point 2).
//! - [`Ledger::protection`]: the no-access runs to apply, as a difference from the last call,
//!   so that protection changes are runs and only changes (point 5: 5,000 single changes a
//!   frame took one frame from 105 to 140 ms).
//!
//! What it does not decide (the runtime must, before a copy may be lazy at all, audit 3.5):
//! every view of a physical page sealed together (points 3), private memory without a second
//! view stays eager (4), a fault may have to wait for a flight (7: [`Landing::after`]).

use crate::ranges::RangeSet;
use crate::{PIECE, SUB, SUBS};

/// Whether a copy's owed bytes come back ahead or on touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadClass {
    Eager,
    Lazy,
}

/// Touches per frame, with hysteresis: a lazy copy turns eager once the CPU touched it in
/// [`PROMOTE`] of the last 8 frames; an eager one turns lazy after [`DEMOTE`] frames
/// without a touch. Touches of an eager copy come from the runtime's read watch (sampled
/// landed blocks made no-access, audit 3.6 U0), so an eager copy can still learn it is
/// never read.
#[derive(Clone, Debug)]
pub struct ReadStats {
    history: u64,
    pub class: ReadClass,
}

pub const PROMOTE: u32 = 3;
pub const DEMOTE: u32 = 32;

impl ReadStats {
    pub fn new(class: ReadClass) -> Self {
        ReadStats { history: if class == ReadClass::Eager { u64::MAX } else { 0 }, class }
    }

    /// The class after a frame in which the CPU did or did not touch the copy.
    pub fn end_frame(&mut self, touched: bool) -> ReadClass {
        self.history = self.history << 1 | u64::from(touched);
        let recent = (self.history & 0xFF).count_ones();
        let quiet = self.history & ((1u64 << DEMOTE) - 1) == 0;
        self.class = match self.class {
            ReadClass::Lazy if recent >= PROMOTE => ReadClass::Eager,
            ReadClass::Eager if quiet => ReadClass::Lazy,
            c => c,
        };
        self.class
    }
}

/// Bytes to bring from the card to the CPU side, `(offset, len)` from the copy's start,
/// sub-page aligned; `after` names, per queue, the last flight to wait for first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Landing {
    pub regions: Vec<(u64, u64)>,
    /// `(queue, fence)`, one entry per queue, sorted by queue: the highest fence of that
    /// queue that overwrites any covered sub-page.
    pub after: Vec<(u32, u64)>,
    /// The producer version of each sub-page planned, `(offset, version)`, sorted: a
    /// completion clears a sub-page only if no newer write came since ([`Ledger::landed`]).
    pub versions: Vec<(u64, u64)>,
    /// Planned ahead of any CPU access ([`Ledger::plan_landing`]), not for one.
    pub ahead: bool,
}

impl Landing {
    pub fn bytes(&self) -> u64 {
        self.regions.iter().map(|r| r.1).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Bytes landed ahead, after flights.
    pub landed_ahead: u64,
    /// Bytes landed because the CPU touched them.
    pub landed_on_touch: u64,
    /// CPU accesses that had to land something first (faults, or our own readers).
    pub touches: u64,
    /// Owed bytes written again by the card before anyone read them: copies never made.
    pub superseded: u64,
    /// Bytes a completed landing did not clear because a newer write came after its plan.
    pub kept_newer: u64,
}

/// One host copy's owed bytes.
#[derive(Clone, Debug)]
pub struct Ledger {
    size: u64,
    owed: RangeSet,
    /// The version of the write that made each owed sub-page owed, by offset. Versions
    /// count writes in the order they were reported, whatever queue or fence they came
    /// from, so two queues with fence values of their own cannot be confused.
    versions: std::collections::BTreeMap<u64, u64>,
    /// The last version given out.
    version: u64,
    /// Owed sub-pages a queued flight overwrites whole: `(start, end, queue, fence)`.
    doomed: Vec<(u64, u64, u32, u64)>,
    sealed: RangeSet,
    touched: bool,
    pub stats: ReadStats,
    pub counters: Counters,
}

fn down(x: u64) -> u64 {
    x / SUB * SUB
}
fn up(x: u64) -> u64 {
    x.div_ceil(SUB) * SUB
}

impl Ledger {
    pub fn new(size: u64, class: ReadClass) -> Self {
        Ledger {
            size,
            owed: RangeSet::new(),
            versions: std::collections::BTreeMap::new(),
            version: 0,
            doomed: Vec::new(),
            sealed: RangeSet::new(),
            touched: false,
            stats: ReadStats::new(class),
            counters: Counters::default(),
        }
    }

    pub fn owed(&self) -> &RangeSet {
        &self.owed
    }

    /// A flight's compare found these sub-pages changed (`(piece, mask)` as
    /// [`crate::subpiece::changed`] gives, piece 0 at the copy's start). Owed sub-pages
    /// written again were never landed: those copies are not made.
    pub fn flight_wrote(&mut self, flight: u64, pieces: &[(u64, u16)]) {
        self.flight_wrote_on(0, flight, pieces);
    }

    /// [`Ledger::flight_wrote`] for a flight of `queue`.
    pub fn flight_wrote_on(&mut self, queue: u32, flight: u64, pieces: &[(u64, u16)]) {
        self.version += 1;
        let version = self.version;
        for &(p, mask) in pieces {
            for s in (0..u64::from(SUBS)).filter(|s| mask & (1 << s) != 0) {
                let at = p * PIECE + s * SUB;
                if at >= self.size {
                    continue;
                }
                if self.owed.covers(at, at + SUB) {
                    self.counters.superseded += SUB;
                }
                self.owed.insert(at, (at + SUB).min(up(self.size)));
                self.versions.insert(at, version);
            }
        }
        self.doomed.retain(|d| (d.2, d.3) != (queue, flight));
    }

    /// A flight submitted, not yet landed, writes `[start, end)` whole (a copy's destination,
    /// a clear, a declared full overwrite). Owed sub-pages inside it are not landed ahead.
    pub fn will_overwrite(&mut self, flight: u64, start: u64, end: u64) {
        self.will_overwrite_on(0, flight, start, end);
    }

    /// [`Ledger::will_overwrite`] for a flight of `queue`.
    pub fn will_overwrite_on(&mut self, queue: u32, flight: u64, start: u64, end: u64) {
        let (a, b) = (up(start), down(end).min(self.size));
        if a < b {
            self.doomed.push((a, b, queue, flight));
        }
    }

    fn is_doomed(&self, at: u64) -> bool {
        self.doomed.iter().any(|d| d.0 <= at && at + SUB <= d.1)
    }

    /// Per queue, the highest fence that overwrites any sub-page of `regions`.
    fn waits_for(&self, regions: &[(u64, u64)]) -> Vec<(u32, u64)> {
        let mut after: Vec<(u32, u64)> = Vec::new();
        for d in &self.doomed {
            // Any sub-page of the regions inside the doomed range (sub-page aligned both).
            if !regions.iter().any(|&(a, b)| a.max(d.0) + SUB <= b.min(d.1)) {
                continue;
            }
            match after.iter_mut().find(|w| w.0 == d.2) {
                Some(w) => w.1 = w.1.max(d.3),
                None => after.push((d.2, d.3)),
            }
        }
        after.sort_unstable();
        after
    }

    /// What to land now: everything owed and not doomed while eager; nothing while lazy.
    /// Changes nothing: [`Ledger::landed`] clears what the copy brought, once it has.
    pub fn plan_landing(&self) -> Landing {
        if self.stats.class == ReadClass::Lazy {
            return Landing::default();
        }
        let mut take = RangeSet::new();
        for &(a, b) in self.owed.runs() {
            let mut at = a;
            while at < b {
                if !self.is_doomed(at) {
                    take.insert(at, at + SUB);
                }
                at += SUB;
            }
        }
        let regions: Vec<(u64, u64)> = take.runs().iter().map(|&(a, b)| (a, b - a)).collect();
        Landing { versions: self.versions_of(&regions), regions, after: Vec::new(), ahead: true }
    }

    /// [`Ledger::plan_landing`] and [`Ledger::landed`] at once, for a caller whose copy
    /// cannot fail.
    pub fn landing(&mut self) -> Landing {
        let l = self.plan_landing();
        self.landed(&l);
        l
    }

    /// The versions of the owed sub-pages in `regions`.
    fn versions_of(&self, regions: &[(u64, u64)]) -> Vec<(u64, u64)> {
        regions.iter().flat_map(|&(a, n)| self.versions.range(a..a + n).map(|(&k, &v)| (k, v))).collect()
    }

    /// What must be landed before the CPU (the title, a reader of ours, or a host call)
    /// reads or writes `[start, end)`, and, per queue, the last flight to wait for first if a
    /// queued one overwrites any of it (the access races that flight; landing the version
    /// after it is one of the outcomes the console allows, and the only one that cannot
    /// tear). Changes nothing: the bytes stay owed until [`Ledger::landed`] says the copy
    /// was made, so a copy that fails is asked for again.
    pub fn plan_cpu_access(&self, start: u64, end: u64) -> Landing {
        let (a, b) = (down(start), up(end).min(up(self.size)));
        let regions: Vec<(u64, u64)> = self.owed.within(a, b).collect();
        if regions.is_empty() {
            return Landing::default();
        }
        let after = self.waits_for(&regions);
        let regions: Vec<(u64, u64)> = regions.iter().map(|&(x, y)| (x, y - x)).collect();
        Landing { versions: self.versions_of(&regions), regions, after, ahead: false }
    }

    /// The copy of a [`Ledger::plan_cpu_access`] landing was made: its bytes are no
    /// longer owed. Bytes a flight wrote again since the plan stay owed (they were
    /// owed again by [`Ledger::flight_wrote`] after the plan; the landed copy may be
    /// older than them only if the plan's `after` was not waited for).
    pub fn landed(&mut self, l: &Landing) {
        if l.regions.is_empty() {
            return;
        }
        if !l.ahead {
            self.touched = true;
            self.counters.touches += 1;
        }
        // Only the sub-pages still at the version the plan saw: one a flight wrote again
        // since stays owed, and is planned again with its new version.
        let mut brought = 0;
        for &(at, version) in &l.versions {
            if self.versions.get(&at) == Some(&version) {
                self.versions.remove(&at);
                self.owed.remove(at, (at + SUB).min(up(self.size)));
                brought += SUB;
            } else {
                self.counters.kept_newer += SUB;
            }
        }
        if l.ahead {
            self.counters.landed_ahead += brought;
        } else {
            self.counters.landed_on_touch += brought;
        }
    }

    /// [`Ledger::plan_cpu_access`] and [`Ledger::landed`] at once, for a caller whose
    /// copy cannot fail.
    pub fn before_cpu_access(&mut self, start: u64, end: u64) -> Landing {
        let l = self.plan_cpu_access(start, end);
        self.landed(&l);
        l
    }

    /// The read watch saw the CPU touch landed bytes (an eager copy learning it is read).
    pub fn touched(&mut self) {
        self.touched = true;
    }

    /// Ends a frame: the class may change; turning eager lands what is owed.
    pub fn end_frame(&mut self) -> Landing {
        let was = self.stats.class;
        let now = self.stats.end_frame(std::mem::take(&mut self.touched));
        if was == ReadClass::Lazy && now == ReadClass::Eager { self.landing() } else { Landing::default() }
    }

    /// Protection to change so that exactly the owed bytes are no-access: `(seal, open)`, each
    /// a list of runs (one `VirtualProtect` per run, on every view of the pages).
    pub fn protection(&mut self) -> (Vec<(u64, u64)>, Vec<(u64, u64)>) {
        let want = if self.stats.class == ReadClass::Lazy { self.owed.clone() } else { RangeSet::new() };
        let diff = |x: &RangeSet, y: &RangeSet| {
            let mut d = x.clone();
            for &(a, b) in y.runs() {
                d.remove(a, b);
            }
            d.runs().to_vec()
        };
        let (seal, open) = (diff(&want, &self.sealed), diff(&self.sealed, &want));
        self.sealed = want;
        (seal, open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eager_lands_all_but_what_a_queued_flight_overwrites() {
        let mut l = Ledger::new(4 * PIECE, ReadClass::Eager);
        l.flight_wrote(1, &[(0, 0b1111), (2, 1)]);
        l.will_overwrite(2, SUB, 3 * SUB);
        let got = l.landing();
        assert_eq!(got.regions, vec![(0, SUB), (3 * SUB, SUB), (2 * PIECE, SUB)]);
        // Flight 2 writes them again: the first version was never copied.
        l.flight_wrote(2, &[(0, 0b0110)]);
        assert_eq!(l.counters.superseded, 2 * SUB);
        assert_eq!(l.landing().regions, vec![(SUB, 2 * SUB)]);
    }

    #[test]
    fn lazy_lands_on_touch_and_seals_in_runs() {
        let mut l = Ledger::new(2 * PIECE, ReadClass::Lazy);
        l.flight_wrote(1, &[(0, 0xFFFF), (1, 0b11)]);
        assert!(l.landing().is_empty());
        let (seal, open) = l.protection();
        assert_eq!((seal, open), (vec![(0, PIECE + 2 * SUB)], vec![]));
        let t = l.before_cpu_access(SUB + 8, SUB + 16);
        assert_eq!(t.regions, vec![(SUB, SUB)]);
        let (seal, open) = l.protection();
        assert!(seal.is_empty());
        assert_eq!(open, vec![(SUB, 2 * SUB)]);
        assert!(l.before_cpu_access(SUB, 2 * SUB).is_empty());
    }

    #[test]
    fn a_touch_of_doomed_bytes_waits_for_the_flight() {
        let mut l = Ledger::new(PIECE, ReadClass::Lazy);
        l.flight_wrote(1, &[(0, 1)]);
        l.will_overwrite(7, 0, SUB);
        assert_eq!(l.before_cpu_access(0, 4).after, vec![(0, 7)]);
    }

    /// Two adjacent owed sub-pages, overwritten by flights at fences 4 and 9: a CPU
    /// access over both waits for 9, not the first one found.
    #[test]
    fn a_touch_waits_for_the_last_flight_over_every_page() {
        let mut l = Ledger::new(PIECE, ReadClass::Lazy);
        l.flight_wrote(1, &[(0, 0b11)]);
        l.will_overwrite(4, 0, SUB);
        l.will_overwrite(9, SUB, 2 * SUB);
        let plan = l.plan_cpu_access(0, 2 * SUB);
        assert_eq!(plan.regions, vec![(0, 2 * SUB)]);
        assert_eq!(plan.after, vec![(0, 9)]);
        // Only the first page: only fence 4.
        assert_eq!(l.plan_cpu_access(0, 8).after, vec![(0, 4)]);
        // Two flights over one page: the later.
        l.will_overwrite(6, 0, SUB);
        assert_eq!(l.plan_cpu_access(0, 8).after, vec![(0, 6)]);
    }

    #[test]
    fn waits_are_kept_per_queue() {
        let mut l = Ledger::new(PIECE, ReadClass::Lazy);
        l.flight_wrote(1, &[(0, 0b111)]);
        l.will_overwrite_on(0, 12, 0, SUB);
        l.will_overwrite_on(1, 3, SUB, 2 * SUB);
        l.will_overwrite_on(1, 5, 2 * SUB, 3 * SUB);
        assert_eq!(l.plan_cpu_access(0, 3 * SUB).after, vec![(0, 12), (1, 5)]);
        // A flight of queue 1 with fence 12 lands: queue 0's fence 12 still stands.
        l.flight_wrote_on(1, 12, &[]);
        assert_eq!(l.plan_cpu_access(0, SUB).after, vec![(0, 12)]);
        l.flight_wrote_on(0, 12, &[]);
        assert!(l.plan_cpu_access(0, SUB).after.is_empty());
    }

    #[test]
    fn a_failed_copy_leaves_the_bytes_owed_and_a_retry_lands_them() {
        let mut l = Ledger::new(PIECE, ReadClass::Lazy);
        l.flight_wrote(1, &[(0, 0b1)]);
        let plan = l.plan_cpu_access(0, 16);
        assert_eq!(plan.regions, vec![(0, SUB)]);
        // The copy failed: nothing is called; the bytes are still owed and sealed.
        assert!(l.owed().covers(0, SUB));
        let (seal, _) = l.protection();
        assert_eq!(seal, vec![(0, SUB)]);
        // The retry plans the same and lands.
        let retry = l.plan_cpu_access(0, 16);
        assert_eq!(retry, plan);
        l.landed(&retry);
        assert!(l.owed().is_empty());
        assert_eq!(l.counters.landed_on_touch, SUB);
        // A CPU write after the landing needs nothing more.
        assert!(l.plan_cpu_access(0, 4).is_empty());
    }

    /// Two views of the same allocation reach the same ledger (the runtime keys
    /// ledgers by physical backing, not address): an access through either lands once.
    #[test]
    fn two_aliases_of_one_allocation_land_once() {
        let mut l = Ledger::new(2 * PIECE, ReadClass::Lazy);
        l.flight_wrote(1, &[(1, 1 << 2)]);
        let at = PIECE + 2 * SUB;
        let first = l.before_cpu_access(at + 100, at + 104); // through view A
        assert_eq!(first.regions, vec![(at, SUB)]);
        assert!(l.before_cpu_access(at, at + 8).is_empty()); // through view B: landed already
        assert_eq!(l.counters.touches, 1);
    }

    /// Two queues with fence values of their own write the same sub-page; a landing planned
    /// between the writes completes after the second: it must not clear the newer bytes.
    #[test]
    fn an_old_completion_never_clears_a_newer_write() {
        let mut l = Ledger::new(PIECE, ReadClass::Lazy);
        l.flight_wrote_on(0, 4, &[(0, 0b11)]); // queue 0, fence 4
        let plan = l.plan_cpu_access(0, 2 * SUB);
        assert_eq!(plan.regions, vec![(0, 2 * SUB)]);
        l.flight_wrote_on(1, 2, &[(0, 0b01)]); // queue 1, a lower fence of its own, later
        l.landed(&plan);
        // Sub-page 1 came with the plan; sub-page 0 was written again: still owed.
        assert!(l.owed().covers(0, SUB) && !l.owed().covers(SUB, 2 * SUB));
        assert_eq!(l.counters.kept_newer, SUB);
        let again = l.plan_cpu_access(0, 2 * SUB);
        assert_eq!(again.regions, vec![(0, SUB)]);
        l.landed(&again);
        assert!(l.owed().is_empty());
    }

    /// Eager landings are planned and completed too: one that fails leaves everything owed,
    /// and one completed late keeps what was written meanwhile.
    #[test]
    fn a_failed_or_late_eager_landing_keeps_what_it_did_not_bring() {
        let mut l = Ledger::new(PIECE, ReadClass::Eager);
        l.flight_wrote(1, &[(0, 0b111)]);
        let plan = l.plan_landing();
        assert_eq!(plan.regions, vec![(0, 3 * SUB)]);
        // The copy failed: nothing is cleared.
        assert!(l.owed().covers(0, 3 * SUB));
        l.flight_wrote(2, &[(0, 0b010)]);
        l.landed(&plan);
        assert_eq!(l.owed().runs(), &[(SUB, 2 * SUB)]);
        assert_eq!((l.counters.landed_ahead, l.counters.kept_newer), (2 * SUB, SUB));
        assert_eq!(l.counters.touches, 0, "a landing ahead is not a CPU touch");
    }

    /// A plan completed twice (a retry after a timeout that did land) changes nothing more.
    #[test]
    fn completing_a_plan_twice_is_harmless() {
        let mut l = Ledger::new(PIECE, ReadClass::Lazy);
        l.flight_wrote(1, &[(0, 1)]);
        let plan = l.plan_cpu_access(0, 8);
        l.landed(&plan);
        l.flight_wrote(2, &[(0, 1)]);
        l.landed(&plan);
        assert!(l.owed().covers(0, SUB), "the second completion of an old plan cleared a newer write");
    }

    #[test]
    fn classes_move_with_hysteresis() {
        let mut s = ReadStats::new(ReadClass::Lazy);
        assert_eq!(s.end_frame(true), ReadClass::Lazy);
        assert_eq!(s.end_frame(false), ReadClass::Lazy);
        assert_eq!(s.end_frame(true), ReadClass::Lazy);
        assert_eq!(s.end_frame(true), ReadClass::Eager);
        for _ in 0..DEMOTE - 1 {
            assert_eq!(s.end_frame(false), ReadClass::Eager);
        }
        assert_eq!(s.end_frame(false), ReadClass::Lazy);
    }

    #[test]
    fn turning_eager_lands_what_is_owed() {
        let mut l = Ledger::new(PIECE, ReadClass::Lazy);
        l.flight_wrote(1, &[(0, 0b1001)]);
        for _ in 0..PROMOTE - 1 {
            let _ = l.before_cpu_access(0, 1);
            l.flight_wrote(1, &[(0, 1)]);
            assert!(l.end_frame().is_empty());
        }
        let _ = l.before_cpu_access(0, 1);
        l.flight_wrote(1, &[(0, 1)]);
        assert_eq!(l.end_frame().regions, vec![(0, SUB), (3 * SUB, SUB)]);
    }
}
