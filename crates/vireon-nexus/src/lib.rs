//! NEXUS: the bookkeeping half of VIREON's plan for the console's one memory on a PC with
//! two (`docs/vireon/ROADMAP.md`). It holds no Windows or D3D12 code and is tested on any
//! host; `victory-gpu` is meant to call it from the places named in each module.
//!
//! Why these three pieces, from `docs/unified-memory-audit.md` (3.1, 3.3, 3.6):
//!
//! - **The card fetches 98 MB a frame to put 16.** A 64 KiB piece is the unit of the compare
//!   and of the fetch, and one changed dword flags all of it. [`subpiece`] keeps a hash per
//!   4 KiB inside the piece, computed from the very loads the compare already makes, and
//!   turns the changed sub-pages into the fewest copy regions worth their per-region cost.
//! - **The title's code reads 2.5 to 5.5 % of what shaders wrote; about 96 % of the card's
//!   stores are overwritten before any CPU read.** Landing everything after every flight
//!   copies versions nobody reads. [`ledger`] keeps what the card holds newer than the CPU
//!   side as *owed* and lands it only where a class rule or a touch requires it, so a
//!   version that a later flight replaces is never copied at all.
//! - **Lazy landing was built twice and lost** (upstream PR 3118: 1.7-2.0x the eager cost):
//!   every armed page was drained at the next submission, each page cost two protection
//!   changes, and pages read every frame faulted every frame. [`ledger::ReadClass`] keeps a
//!   copy eager once it is read often (with hysteresis), owed blocks survive across
//!   submissions instead of being drained, and protection is planned in runs, not pages.
//!
//! Correctness is checked against a reference memory in `tests` (`sim`): every CPU read in
//! randomized traces of CPU writes, flights with partial and whole overwrites, and reads,
//! sees exactly the bytes a single shared memory would hold.

pub mod flight;
pub mod ledger;
pub mod owner;
pub mod ranges;
pub mod subpiece;

#[cfg(test)]
mod sim;

/// The compare's and the guards' unit, as in `victory-gpu` (`shadow.rs` `PIECE`).
pub const PIECE: u64 = 64 << 10;
/// The host page: the unit of protection, and of NEXUS's finer tracking.
pub const SUB: u64 = 4 << 10;
/// Sub-pages per piece; a piece's sub-page set fits a `u16`.
pub const SUBS: u32 = (PIECE / SUB) as u32;
