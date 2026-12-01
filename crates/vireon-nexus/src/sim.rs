//! A copy, its CPU side, its card side and the one memory the console would have, driven by
//! random traces; every CPU read is checked against the one memory. Three ways of bringing
//! shader writes back are run on the same traces:
//!
//! - **pieces**: today's: every 64 KiB piece a flight changed is fetched after it;
//! - **sub-pages**: [`crate::subpiece`]'s 4 KiB sub-pages, landed after every flight;
//! - **NEXUS**: the [`Ledger`] (owed bytes, classes, queued overwrites) over sub-pages.
//!
//! The traces follow the census the audit quotes (3.3): the card writes sparse dwords across
//! big ranges, rewrites most of what it wrote before the CPU looks, and the CPU reads a few
//! percent of it.

use crate::ledger::{Landing, Ledger, ReadClass};
use crate::{PIECE, SUB, SUBS};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Way {
    Pieces,
    SubPages,
    Nexus,
}

struct Copy {
    truth: Vec<u8>,
    card: Vec<u8>,
    cpu: Vec<u8>,
    /// CPU-written sub-pages not yet sent up (the write watch's unit).
    dirty: Vec<bool>,
    ledger: Ledger,
    way: Way,
    fetched: u64,
    sent: u64,
}

impl Copy {
    fn new(size: usize, way: Way, class: ReadClass) -> Self {
        Copy {
            truth: vec![0; size],
            card: vec![0; size],
            cpu: vec![0; size],
            dirty: vec![false; size / SUB as usize],
            ledger: Ledger::new(size as u64, class),
            way,
            fetched: 0,
            sent: 0,
        }
    }

    fn land(&mut self, l: &Landing) {
        for &(a, n) in &l.regions {
            let r = a as usize..(a + n) as usize;
            self.cpu[r.clone()].copy_from_slice(&self.card[r]);
            self.fetched += n;
        }
    }

    fn cpu_access(&mut self, a: usize, b: usize) {
        if self.way == Way::Nexus {
            let l = self.ledger.before_cpu_access(a as u64, b as u64);
            self.land(&l);
        }
    }

    fn cpu_write(&mut self, a: usize, b: usize, v: u8) {
        self.cpu_access(a, b);
        self.cpu[a..b].fill(v);
        self.truth[a..b].fill(v);
        for s in a / SUB as usize..b.div_ceil(SUB as usize) {
            self.dirty[s] = true;
        }
    }

    fn cpu_read(&mut self, a: usize, b: usize) {
        self.cpu_access(a, b);
        assert_eq!(self.cpu[a..b], self.truth[a..b], "{:?}: stale read of [{a:#x}, {b:#x})", self.way);
    }

    /// A flight: what the CPU wrote goes up (whole sub-pages: none of them is owed, the
    /// access above landed them first), then the card writes. `whole`: ranges the flight
    /// writes entirely, declared when it is submitted.
    fn flight(&mut self, id: u64, writes: &[(usize, usize, u8)], whole: &[(usize, usize)]) {
        for (s, d) in self.dirty.iter_mut().enumerate() {
            if std::mem::take(d) {
                let r = s * SUB as usize..(s + 1) * SUB as usize;
                self.card[r.clone()].copy_from_slice(&self.cpu[r]);
                self.sent += SUB;
            }
        }
        for &(a, b) in whole {
            self.ledger.will_overwrite(id, a as u64, b as u64);
        }
        // The relay lands the earlier flights' bytes while this one is queued.
        if self.way == Way::Nexus {
            let l = self.ledger.landing();
            self.land(&l);
        }
        let before = self.card.clone();
        for &(a, b, v) in writes {
            self.card[a..b].fill(v);
            self.truth[a..b].fill(v);
        }
        // The compare: which sub-pages differ (what `subpiece::changed` finds).
        let mut pieces = Vec::new();
        for p in 0..self.card.len() / PIECE as usize {
            let mut mask = 0u16;
            for s in 0..SUBS as usize {
                let r = p * PIECE as usize + s * SUB as usize..p * PIECE as usize + (s + 1) * SUB as usize;
                if self.card[r.clone()] != before[r] {
                    mask |= 1 << s;
                }
            }
            if mask != 0 {
                pieces.push((p as u64, mask));
            }
        }
        match self.way {
            Way::Pieces => {
                for &(p, _) in &pieces {
                    let r = (p * PIECE) as usize..((p + 1) * PIECE) as usize;
                    self.cpu[r.clone()].copy_from_slice(&self.card[r]);
                    self.fetched += PIECE;
                }
            }
            Way::SubPages => {
                for &(p, m) in &pieces {
                    for s in (0..SUBS as u64).filter(|s| m & (1 << s) != 0) {
                        let a = (p * PIECE + s * SUB) as usize;
                        self.cpu[a..a + SUB as usize].copy_from_slice(&self.card[a..a + SUB as usize]);
                        self.fetched += SUB;
                    }
                }
            }
            Way::Nexus => self.ledger.flight_wrote(id, &pieces),
        }
    }

    fn end_frame(&mut self) {
        if self.way == Way::Nexus {
            let l = self.ledger.end_frame();
            self.land(&l);
        }
    }
}

/// One frame's events, the same for every way.
enum Event {
    Write(usize, usize, u8),
    Read(usize, usize),
    Flight(u64, Vec<(usize, usize, u8)>, Vec<(usize, usize)>),
    EndFrame,
}

/// `read_share`: how likely a frame's CPU read hits what shaders write.
fn trace(seed: u64, size: usize, frames: usize, read_share: u64) -> Vec<Event> {
    let mut r = Rng(seed | 1);
    let mut ev = Vec::new();
    let mut flight = 0;
    // The card's working area: the first half; the CPU's own data: the rest.
    let half = size / 2;
    for _ in 0..frames {
        for _ in 0..3 {
            for _ in 0..r.below(6) {
                let a = half + r.below((half - 64) as u64) as usize;
                ev.push(Event::Write(a, a + 1 + r.below(64) as usize, r.below(255) as u8 + 1));
            }
            flight += 1;
            let mut writes = Vec::new();
            let mut whole = Vec::new();
            // Sparse dwords over the working area, and sometimes a whole block rewritten.
            for _ in 0..r.below(24) {
                let a = (r.below((half / 4) as u64) * 4) as usize;
                writes.push((a, a + 4, r.below(255) as u8 + 1));
            }
            if r.below(2) == 0 {
                let a = (r.below((half as u64) / SUB - 4) * SUB) as usize;
                let b = a + (1 + r.below(4) as usize) * SUB as usize;
                writes.push((a, b, r.below(255) as u8 + 1));
                whole.push((a, b));
            }
            // Mixed sub-pages: the CPU writes next to what the card writes.
            if r.below(4) == 0 {
                let a = (r.below(half as u64 / 4) * 4) as usize;
                ev.push(Event::Write(a, a + 4, 0xEE));
                writes.push((a + 8, a + 12, 0x77));
            }
            ev.push(Event::Flight(flight, writes, whole));
        }
        for _ in 0..r.below(8) {
            let a = r.below((size - 64) as u64) as usize;
            ev.push(Event::Read(a, a + 1 + r.below(64) as usize));
        }
        if r.below(100) < read_share {
            let a = r.below((half - 256) as u64) as usize;
            ev.push(Event::Read(a, a + 256));
        }
        ev.push(Event::EndFrame);
    }
    ev
}

fn run(way: Way, class: ReadClass, ev: &[Event], size: usize) -> Copy {
    let mut c = Copy::new(size, way, class);
    for e in ev {
        match e {
            Event::Write(a, b, v) => c.cpu_write(*a, *b, *v),
            Event::Read(a, b) => c.cpu_read(*a, *b),
            Event::Flight(id, w, whole) => c.flight(*id, w, whole),
            Event::EndFrame => c.end_frame(),
        }
    }
    // Everything read at the end: nothing owed may be lost.
    c.cpu_read(0, size);
    c
}

#[test]
fn every_way_reads_what_one_memory_holds() {
    let size = 32 * PIECE as usize;
    for seed in 1..40u64 {
        for share in [0, 5, 60, 100] {
            let ev = trace(seed * 7919, size, 40, share);
            for (way, class) in [(Way::Pieces, ReadClass::Eager), (Way::SubPages, ReadClass::Eager), (Way::Nexus, ReadClass::Eager), (Way::Nexus, ReadClass::Lazy)] {
                run(way, class, &ev, size);
            }
        }
    }
}

#[test]
fn nexus_moves_less_than_pieces_on_the_census_mix() {
    let size = 64 * PIECE as usize;
    let (mut pieces, mut subs, mut nexus, mut touches) = (0, 0, 0, 0);
    for seed in 1..20u64 {
        let ev = trace(seed * 104_729, size, 120, 5);
        pieces += run(Way::Pieces, ReadClass::Eager, &ev, size).fetched;
        subs += run(Way::SubPages, ReadClass::Eager, &ev, size).fetched;
        let n = run(Way::Nexus, ReadClass::Eager, &ev, size);
        nexus += n.fetched;
        touches += n.ledger.counters.touches;
    }
    eprintln!("fetched: pieces {} MB, sub-pages {} MB, NEXUS {} MB ({touches} touches)", pieces >> 20, subs >> 20, nexus >> 20);
    assert!(subs * 4 < pieces, "sub-pages {subs} against pieces {pieces}");
    assert!(nexus < subs, "NEXUS {nexus} against sub-pages {subs}");
}
