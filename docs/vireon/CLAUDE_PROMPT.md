# Prompt for Claude Code on your Windows PC

Run Claude Code **on the PC with the GPU and your game dump**, in a clone of this
repository. That's where it can build, run the tests that need an adapter, and read real
play logs. Paste everything between the lines.

---

You are working in VIREON, a fork of VIctory-NVIDIA. It runs an Xbox Series title's own
x86-64 code natively and translates its D3D12.X and shaders to PC D3D12. Read `AGENTS.md`
first and follow it. Its rules about never committing game data and never running
`cargo fmt` are strict.

Then read, in this order:
1. `docs/vireon/ROADMAP.md`: the plan and why.
2. `docs/unified-memory-audit.md` sections 0, 3, 4 and 8: the measurements it rests on.
3. `crates/vireon-nexus/src/` (all of it): the platform-free memory core that is already
   built and tested.

Goal: the title's own 30 fps held without stalls first, then higher, measured with frame
generation **off**. Never claim a frame rate you did not measure. Never trade a correct
picture for speed without a switch that is off by default.

Work in this order. Do one step at a time, each behind its own `VICTORY_*` switch, off by
default. Run `cargo clippy --workspace --all-targets --locked -- -D warnings` and
`cargo test --workspace --locked` green before each commit:

**Step 1: NEXUS-A, sub-page compare (`VICTORY_SUB_PIECES=1`).**
- Add a variant of `CARD_COMPARE` (`crates/victory-gpu/src/host.rs`) built from
  `vireon_nexus::subpiece::SUB_COMPARE_CORE`. The hashes buffer needs 256 bytes per piece
  instead of 16 (`shadow.rs`, the `(size / PIECE + 2) * 16` sizing). The batched variant
  `CARD_COMPARE_BATCH` needs the same change.
- Write a WARP test in the style of `host/torn.rs` that runs the shader over random pieces
  and compares every hash with `vireon_nexus::subpiece::sub_hashes`. Don't go on until it
  passes.
- In the relay's fetch (`relay_card_back` and what it calls), turn each flagged piece's mask
  into regions with `vireon_nexus::subpiece::FetchPlan::new(pieces, region_cost)`. Measure
  `region_cost` with `host::bus`; start at 8 KiB. Fetch and merge only those regions.
  Keep `torn` and `VICTORY_FETCH_CHECK` working.
- Report the frame-account line's "copying back ... MB" and ms before and after on the same
  route, using the launcher's RUNS & COMPARE with presets Shipped against Custom +
  `VICTORY_SUB_PIECES=1`.

**Step 2: U0 read watch (`VICTORY_READ_WATCH=1`, diagnostic).** As audit 3.6 U0 describes:
sample landed blocks to no-access after a landing (`land.rs` `Notes::flush`). In `on_write`
(`watch.rs`), reopen them and count touches per host copy and per code address, the title's
code apart from the layer's. Log a per-copy table every few seconds. Leave out ranges the
kernel is known to touch.

**Step 3: NEXUS-B classes 1 and 2 (`VICTORY_NEXUS_OWED=1`).** One
`vireon_nexus::ledger::Ledger` per host copy with a card side. Copies the read watch never
saw touched don't land. Copies read in 3 of 8 frames land ahead, skipping sub-pages a queued
flight declares it overwrites whole (`Ledger::will_overwrite`, fed from the flights'
declared writes). Every reader of the layer's own (`host::read`, `read_into`, `copy_mapped`,
`read_there`) must call `before_cpu_access` and land what it returns before reading. Check
with `VICTORY_UPCOPY_CHECK=1`. Do **not** do class 3 (lazy on fault) until 1 and 2 have run
clean in the game for an hour.

**Step 4: PULSE item 1, per-list summaries.** Make the spans, write ranges, fill sources and
has-copy flag once when a host list closes, on the list threads. Replace the repeated walks
in `blocked_by`, `copy_spans`, `refresh_front`, `run_deferred`, `declared_writes` and
`joinable` (audit 4.3.5). Add equivalence tests (old walk = summary) on random step lists.
Measure "preparing" ms in the frame-account line.

**Step 5:** the remaining PULSE items and Phase 5 of the roadmap, in its order.

For every step, write in the module's `//!` doc what was measured, on what hardware, and
which run. If a step makes the picture wrong or the frame slower, leave its switch off, write
down why in `docs/vireon/ROADMAP.md`, and go on.

---
