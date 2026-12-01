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
/// sub-page aligned; `after` names the flight to wait for first, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Landing {
    pub regions: Vec<(u64, u64)>,
    pub after: Option<u64>,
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
}

/// One host copy's owed bytes.
#[derive(Clone, Debug)]
pub struct Ledger {
    size: u64,
    owed: RangeSet,
    /// Owed sub-pages a queued flight overwrites whole, with that flight.
    doomed: Vec<(u64, u64, u64)>,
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
            }
        }
        self.doomed.retain(|d| d.2 != flight);
    }

    /// A flight submitted, not yet landed, writes `[start, end)` whole (a copy's destination,
    /// a clear, a declared full overwrite). Owed sub-pages inside it are not landed ahead.
    pub fn will_overwrite(&mut self, flight: u64, start: u64, end: u64) {
        let (a, b) = (up(start), down(end).min(self.size));
        if a < b {
            self.doomed.push((a, b, flight));
        }
    }

    fn is_doomed(&self, at: u64) -> Option<u64> {
        self.doomed.iter().find(|d| d.0 <= at && at + SUB <= d.1).map(|d| d.2)
    }

    /// What to land now: everything owed and not doomed while eager; nothing while lazy.
    pub fn landing(&mut self) -> Landing {
        if self.stats.class == ReadClass::Lazy {
            return Landing::default();
        }
        let mut take = RangeSet::new();
        for &(a, b) in self.owed.runs() {
            let mut at = a;
            while at < b {
                if self.is_doomed(at).is_none() {
                    take.insert(at, at + SUB);
                }
                at += SUB;
            }
        }
        for &(a, b) in take.runs() {
            self.owed.remove(a, b);
        }
        let l = Landing { regions: take.runs().iter().map(|&(a, b)| (a, b - a)).collect(), after: None };
        self.counters.landed_ahead += l.bytes();
        l
    }

    /// The CPU (the title, a reader of ours, or a host call) is about to read or write
    /// `[start, end)`: what must be landed first, and after which flight if a queued one
    /// overwrites it (the access races that flight; landing the version after it is one of
    /// the outcomes the console allows, and the only one that cannot tear).
    pub fn before_cpu_access(&mut self, start: u64, end: u64) -> Landing {
        let (a, b) = (down(start), up(end).min(up(self.size)));
        let regions: Vec<(u64, u64)> = self.owed.within(a, b).collect();
        if regions.is_empty() {
            return Landing::default();
        }
        self.touched = true;
        self.counters.touches += 1;
        let after = regions.iter().filter_map(|&(x, y)| (x..y).step_by(SUB as usize).find_map(|s| self.is_doomed(s))).max();
        for &(x, y) in &regions {
            self.owed.remove(x, y);
        }
        let l = Landing { regions: regions.iter().map(|&(x, y)| (x, y - x)).collect(), after };
        self.counters.landed_on_touch += l.bytes();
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
        assert_eq!(l.before_cpu_access(0, 4).after, Some(7));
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
