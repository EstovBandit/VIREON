# VIREON: the road from 30 to 60

VIREON is this repository: the VIctory-NVIDIA fork (imported at its `main` of 2026-12-01),
plus a launcher (`launcher/`), the NEXUS memory core (`crates/vireon-nexus`) and this plan.
**NEXUS** is the name for the work on the console's one memory on a PC with two.

This plan builds on `docs/unified-memory-audit.md`, the fork's own audit, which measured
this code base. Where the two disagree, the audit's measurements win. Every claim below
names its source. Nothing here is an in-game measurement of VIREON's own: no game ran while
this was written, and no GPU was available.

## 1. Where the fork stands

| | Figure | Source |
|---|---|---|
| Frame rate, 1440p | 26-30 fps on an RTX 5070, about 35 on an RTX 5080 | audit 0 |
| What the frame is | the submitting thread: **20-22 ms of preparing** in a 26-29 ms frame; the card idles 8-9 ms | audit 0, 4 |
| The tail | 70-930 ms frames while pipelines compile and the world streams | audit 0, 7.2 |
| Copy-back | 98 MB fetched a frame to put 16 MB (a changed dword flags a 64 KiB piece) | audit 3.1 |
| Copy-back cost | 5.2 ms on an RTX 5080; 57-85 ms on a laptop 5070 Ti | audit 3.1 |
| Memory | 30-46 GB committed; a carded buffer is committed three times | audit 0, 3.2 |

**What 60 fps takes.** A 16.7 ms frame. Preparing alone is 21 ms today, so 60 needs the
submitting thread cut by more than half *and* the card's work and the title's own simulation
to fit in 16.7 ms. The audit (phase 4) says nothing yet shows that is reachable. VIREON's
order is: **a locked 30 without stalls first, then 40, then 60.** Frame generation doesn't
count toward any of these, because it adds frames that are shown, not rendered.

**Your card (RTX 3080, 10 GB).** You get DLSS upscaling but not DLSS frame generation: FSR 3
frame generation at 2x, or the third-party MFG Unlocker (README). 10 GB is below the
16 GB line at which the fork moves windows into CPU-mapped VRAM by itself, and below the
size at which buffer copies get much room on the card. The bus is your cost: on a
12 GB card, copies that stay in system memory cost "tens of milliseconds a pass"
(`shadow.rs:180-187`). That makes NEXUS-A below matter more on your card than on a 5080.

## 2. The earlier proposals (SVUM, EUMT, CCVM, NEXUS), checked against this code

| Idea | In this tree | Verdict |
|---|---|---|
| Asynchronous submission, no wait per submission | Built and on: flights, the relay thread, presents sent ahead | Done. Eight narrower waits remain (audit 4.1) |
| Soft virtual mappings (no kernel call per guest remap) | Built: `VICTORY_SOFT_VIEWS=copies` | Done |
| GPU-to-GPU forwarding instead of a CPU round trip | Built: `VICTORY_CARD_STEPS=2`, with refusals | Close the refusals (U1) |
| Single copy in CPU-mapped VRAM (Resizable BAR) | Built: windows on 16 GB cards by default; `VICTORY_WC_BAR` off | Measure on 10-12 GB cards (launcher) |
| Sparse/tiled textures | Built: `VICTORY_LEVELS_ON_DEMAND`, off (foliage flicker) | Find the flicker, then on |
| Lazy copy-back on fault | Not built; two outside attempts lost or stalled (PR 3118, corgi) | Only with classes and runs (NEXUS-B) |
| Canonical **reserved-buffer** backing of all guest memory | Not built | **Rejected for now.** The runtime removes the device for tile mappings into heaps opened from title memory (`inplace.rs:32`), tiled buffers cannot be mapped, and it discards what works (audit 3.4 route D) |
| Shader write instrumentation (dirty bitmaps) | Never had it; uses a hash pass instead | Doesn't apply. Make the hash pass finer instead (NEXUS-A) |
| Coherence "compiler" / cached plans | Partly: per-list summaries are the concrete form | Yes, as audit 4.3.5, not as a general compiler |
| Per-draw descriptor generation caching | Partly: `VICTORY_TABLE_SAME`, shared/parked tables | Finish: audit 4.3.8 |
| AI prediction, custom kernel driver, Vulkan rewrite, CPU→GPU recompilation | | Rejected: no measured need |

The useful core of the earlier proposals survives as three things: **move less** (NEXUS-A),
**move only what is read** (NEXUS-B), and **prepare once, not six times** (PULSE). The rest
already exists in this tree or was refuted by measurement.

## 2b. Your ideas: what is in the code now

Status as of this commit. **In the runtime** means code in `victory.exe` behind a switch
that is off by default; the launcher's MEMORY tab turns it on. Nothing new has been run in
the game yet.

| Idea | Status |
|---|---|
| Fetch only what changed (4 KiB, not 64 KiB) | **In the runtime**: `VICTORY_SUB_PIECES=1` (NEXUS-A). Sub-page compare shaders `CARD_COMPARE_SUB`/`CARD_COMPARE_BATCH_SUB` and the relay fetch in `host.rs`. The shaders passed on WARP (the NEXUS workflow, windows-latest): every hash equals `vireon_nexus::subpiece::sub_hashes`, and they flag exactly the sub-pages written. Not yet run in the game. The log line "sub-page compares ... MB a frame ... not fetched" shows the saving |
| Owed bytes / land only what is read / dead-transfer elimination | **Library only** (`vireon_nexus::ledger`, tested against a reference memory). Not wired: needs the read watch first (Phase 0, 2) |
| Read classes with hysteresis, protection in runs | **Library only** (`ledger::ReadStats`, `Ledger::protection`) |
| Wait only for the GPU work that matters | **In the runtime** for memory-value waits: `VICTORY_VALUE_WAIT_NARROW=1` (`host.rs` `late_met`) |
| Fewer compile hitches | **In the runtime**: refused shaders remembered, `VICTORY_CACHE_REFUSALS=1` (`shader_cache.rs`); shorter pipeline waits were already there (`VICTORY_PIPELINE_WAIT_MS`) |
| Less RAM from texture staging | **In the runtime**: `VICTORY_STAGING_IDLE_MS=<ms>` (`texture.rs`) |
| CPU-mapped VRAM (ReBAR) single copies | Already upstream: `VICTORY_WINDOWS_BAR_MB`, `VICTORY_WC_BAR` (launcher) |
| Sparse texture residency | Already upstream: `VICTORY_LEVELS_ON_DEMAND` (launcher; flicker known) |
| Async submission, soft mappings, GPU-side forwarding | Already upstream and on |
| Torn read-back detection | Already upstream: `VICTORY_FETCH_CHECK` (launcher, diagnostic); immutable snapshots not built |
| Per-list submission summaries (the "compiled coherence plan") | Not built (Phase 4, item 1) |
| Per-draw descriptor/bind repeat filtering | Partly upstream (`VICTORY_TABLE_SAME`); rest not built (Phase 4) |
| Title told its own memory use | Not built: needs a count of the title's own commit (Phase 5) |
| Residency priorities | Already upstream for some resources (`host.rs` `SetResidencyPriority`); render-target room test not built |
| Present on the frame clock | Not built (Phase 6) |
| Canonical reserved-buffer backing of all memory | Rejected: tile mappings into title-memory heaps remove the device (`inplace.rs`) |
| A/B testing loop | **Built**: launcher RUNS & COMPARE |

**Frame-time protocol (control, variants, commands, counters):** see
[BENCH-PROTOCOL.md](BENCH-PROTOCOL.md).

**2026-12-01 05:20 log (the GPU hang):** see [LOG-2026-12-01-0520.md](LOG-2026-12-01-0520.md):
crash suspects, the per-frame cost table and the strategies ranked by expected payoff.

**2026-12-01 log:** see [LOG-2026-12-01.md](LOG-2026-12-01.md). It covers the missing
textures (a texture cap accounting bug, fixed), hair (an optimizer fold, fixed), the BAR
switches (no effect on Windows 10), and a frame that is CPU-bound with the card busy
4 ms of 69. It also has the ranked experiment table and the Windows A/B commands.

## 3. The plan

Each step goes behind a switch that stays off until a run measures it, in the fork's own style.
It is judged in the **launcher** (RUNS & COMPARE: same route, A against B, frame generation
off) and by `VICTORY_UPCOPY_CHECK` / `VICTORY_FETCH_CHECK` for correctness.

### Phase 0: instruments (partly done)

- **Done: the launcher.** It starts each run with a named set of switches and reads the
  runtime's own `frame times` and frame-account lines from the play log. It reports average
  fps, median, p99, hitches per minute, and whether the frame was bound by the CPU
  (preparing) or the GPU. It compares any two runs.
- **U0 read watch** (audit 3.6): after a landing, sample landed blocks to no-access and count
  title touches by code address in `on_write` (`watch.rs`). This produces the per-copy
  read table that NEXUS-B's classes are built from. Leave out ranges the kernel is known
  to touch.
- **A `Host::submit` bench** on WARP with `Shadow::unbacked` (audit 4.3). It's the only way
  to judge PULSE without the title.

### Phase 1, NEXUS-A: fetch the 4 KiB that changed, not the 64 KiB around it

*The largest copy waste the audit measured, and the step most likely to work as designed.*

- `CARD_COMPARE` (`host.rs`) already loads a piece as 64 threads x 64 steps. Steps
  `4s..4s+4` are exactly sub-page `s`. `vireon_nexus::subpiece::SUB_COMPARE_CORE` restarts
  the hash per sub-page and folds the 16 columns on 16 threads (64 serial steps were on
  one thread before). It makes no extra loads, and hashes grow from 16 to 256 bytes per
  piece (0.7 MB for the 174 MB heap).
- The `differs` dword carries the 16-bit sub-page mask. `relay_card_back` asks
  `subpiece::FetchPlan` for regions (runs joined across gaps smaller than one region's cost),
  and `safecopy::merge` runs per region.
- **Check:** compile the shader through the existing `hlsl` path. On WARP, compare its
  hashes with `vireon_nexus::subpiece::sub_hashes` for random pieces, as `host/torn.rs`
  does for `torn::hash`. Update `torn`'s 31-bit fold (it becomes 15 bits) or keep it beside
  the mask.
- **Switch:** `VICTORY_SUB_PIECES=1`. **Expected:** copy-back MB a frame (the frame-account
  line's "copying back ... MB") falls from about 98 toward the 16 MB actually put, so
  copy-back time falls with it on bus-bound machines. The upper bound is about 6x. In the
  sparse synthetic trace of `vireon-nexus` it was 12x (4,188 → 342 MB), but that trace's
  writes are sparser than the game's.

### Phase 2, NEXUS-B: owed bytes, read classes, runs of protection

- `vireon_nexus::ledger::Ledger` per host copy. Shader writes are *owed*, not landed. An
  **eager** copy (read in 3 of the last 8 frames) lands them ahead, except sub-pages a queued
  flight overwrites whole, which are never copied. A **lazy** copy (untouched for 32 frames)
  lands them on first touch.
- Order, as the audit says (U2):
  1. Copies with no title read in U0's sample never land. Low risk.
  2. Copies read every frame stay eager. Low risk.
  3. Section views only: lazy on touch, sealed in runs (`Ledger::protection` returns
     differences as runs), kept sealed across frames. High risk: all of audit 3.5 applies.
     Every reader of the layer's own (`host::read`, `read_into`, `copy_mapped`,
     `read_there`) and every host call the title passes the memory to must call
     `before_cpu_access` first, because `safecopy` turns a fault into "unmapped" and reads
     zeros. Private memory without a second view stays eager. A page in more than 64 views
     stays eager.
- **Switch:** `VICTORY_NEXUS_OWED=1|2|3` (the class steps above).
- **Expected:** frees CPU time on the landing threads (about 30 ms a frame of thread time on
  a 5080, 3703 Ym1r1710). Frame time improves where the submitting thread waits on a
  landing (audit 4.1, row 1).

### Phase 3, U1: the layer reads the card, not title memory

Close `VICTORY_CARD_STEPS` refusals in the order the run's log lines give them
("not done on the card: {why}", `host.rs`): fills of root constants that aren't 256-aligned,
"a texture reads it", sources more than 4 MiB apart, more than 12,288 steps. Then make table
constants at 256-aligned addresses into root views (`draw.rs`), as root views already are.

### Phase 4, PULSE: the submitting thread (the only road to 60)

1. **Summaries per list, made when the list closes** (audit 4.3.5). Every submission walks
   its steps 5-6 times (`blocked_by`, `copy_spans`, `refresh_front`, `run_deferred`,
   `declared_writes`, `joinable`), at 5.8-18.5 ms of planning. Make the spans, write ranges,
   fill sources and the has-copy flag once, on the list threads.
2. **Value waits for declaring flights only**, as reads already do (4.3.3).
3. **Sweep idle objects without a settle** every 1.5 s (4.3.2).
4. **Per-draw repeats filtered** on list threads: vertex and index binds, root constants and
   views. No allocation or hash of table records per draw (4.3.8). Outdoors, two thirds of
   translation is descriptor tables.
5. **A second stage**: split `Host::submit` after `send::take` (4.3.6). This is the
   highest-risk item, and it comes last, after 1-4 have shrunk what has to be split.

### Phase 5: textures and memory

- Drop a texture's staging after a clean upload. The digest already lives apart from the
  bytes, and staging was 2.1-5.2 GB (audit 5.3).
- Detile per level or per written page, not the whole texture (5.3).
- Find the foliage flicker of `VICTORY_LEVELS_ON_DEMAND` (2.2-3.0 GB of VRAM), then turn it
  on. Tiles of a reserved texture are never taken back while it lives (`tiles.rs:41`).
- Residency: no `SetResidencyPriority`/`Evict` anywhere. Render targets made with no room
  test (5.4).
- Tell the title its own memory use, not the process's commit (`xmem.rs`, audit 6.5). Needs a run.

### Phase 6: stalls and pacing

- Pipeline wait budget (500 ms → a frame for ordinary draws). The launcher's "Short pipeline
  waits" experiment tries it today.
- Cache translator refusals so they aren't retried every start (7.2.4).
- Present on the frame clock for a locked 30 (4.4).

## 4. Open issues known from the code

From the audit's section 9, 5.4 and 6. Items it lists as fixed on its branch are left out.

| Issue | Where | Effect |
|---|---|---|
| Levels on demand shipped off: foliage flicker | `tiles.rs`, `play.rs` | 2.2-3.0 GB VRAM not saved |
| Pool small textures off: trees flash | `play.rs` `VICTORY_POOL_SMALL` | ~800 MB VRAM, 10→13 fps on an RTX 2060 not taken |
| Copy-back classes (#3838) pulled faces and hair to a point | `play.rs` comment; `shadow.rs` UNIFIED_ALIAS | Stale shader writes through aliases; NEXUS-B must handle all views of a page |
| A refused buffer copy is never asked again | `shadow.rs` ("a copy turned down is not asked for again") | A buffer that met a full card stays on the bus all session (U4) |
| A depth target with unordered access copies its whole twin per use | `resource.rs` | Card time and memory |
| Render targets made with no room test; no eviction | `resource.rs` | Over budget, Windows pages VRAM out (ended runs 20 and 24) |
| `XMemGetWorkingSetStatistics` reports process commit as the title's | `xmem.rs` | The title may think it is 13 GB over budget |
| `VICTORY_READ_WATCH` named but missing | `texback.rs:7` | U0 not built |
| Freeing in-place memory still fails until the heap goes | `watch.rs`, `inplace.rs` | Blocks `VICTORY_INPLACE` |
| 64-lane wave emulation | `emit/` | The largest shader cost (11.9 ms and 15 ms passes left out by the launcher) |
| No end-to-end test of `Host::submit` | | PULSE cannot be judged without the title |

The earlier chat mentioned issue numbers 4690-4723. These were not verified for this
document: this session could not read the upstream issue tracker. Check them on
GitHub before relying on them.

## 5. What success looks like

| Milestone | Measure (launcher, frame generation off) |
|---|---|
| A locked 30 | p99 ≤ 40 ms, < 1 hitch over 50 ms per minute on a fixed route |
| NEXUS-A done | "copying back" MB a frame down by at least 3x, no picture change |
| NEXUS-B done | landing threads' CPU time halved; `VICTORY_UPCOPY_CHECK` clean |
| PULSE done | "preparing" below 12 ms on a 5080-class CPU |
| 60 | median ≤ 16.7 ms with frame generation off |
