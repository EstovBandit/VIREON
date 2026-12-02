# Frame-time protocol: RTX 3080 10 GB, toward 16.67 ms

> **Updated 2026-12-03:** `REVIEW-2026-12-03.md` section 6 has the current commands: Series S picture pinned,
> warm and streaming routes, a graphics reference set (`-Reference`), the memory on the critical path
> (`mem_crit_ms`, target under 1 ms at p95), setups listed and matched, spikes matched with their sources.
>
> **Updated 2026-12-02:** the measurement, the summary's rules, the default variants and the
> commands are now those of `REVIEW-2026-12-02.md` (sections 1, 7 and 8). The control is named
> in `set.json`; crashed and CSV-less trials are reported and never counted; GPU frames count
> only when every timed list completed; CPU numbers are of the route.

**Starting point:** `a40d31e9512edea9952ddd78f8bf25e3c0cd813f`. The changes below are in the
commit that adds this file; record the SHA you build (`git rev-parse HEAD`). The trials script
writes it into each trial folder's `set.json`.

**Baseline:** the pre-push gameplay reports (`Pasted text(20261201-060728).txt`) were not
attached to the session that wrote this. Their figures are taken as quoted, for example
11.0–28.8 ms in the combined refresh bucket. **No gameplay number in this document was
measured:** the game cannot run where these changes were made. Every gain below is unmeasured
until the trials run.

## 1. The control

The pre-push run ended in a device hang (`0x887A0006`). The control removes what can hang or
break the picture. That includes NEXUS-A's 4 KiB copy-back (`VICTORY_SUB_PIECES=1`): its first
shaders read past the end of a copy's buffer, which hung the card in every run that had it on.
Test the fixed version as a variant of its own:

| Setting | Control |
|---|---|
| Presents in flight | 1 (`VICTORY_SUBMIT_FRAMES=1`) |
| Texture levels on demand | off (`VICTORY_LEVELS_ON_DEMAND=0`) |
| Residency without waiting | off (`VICTORY_RESIDENT_LATER=0`) |
| Copy-back | 64 KiB pieces, as upstream (NEXUS-A off: its first version hung the card; see `LOG-2026-12-01-1709.md`) |
| Frame generation | off |
| Save, route, profile, resolution, DLSS, cache state | fixed for every trial |

**What the runtime now records**

- **Every present:** `VICTORY_BENCH_CSV` writes
  `frame,elapsed_ms,frame_ms,draws,title_frame`. The `title_frame` column is the game's own
  present count, which pairs the frame CSV with the GPU CSV.
- **Every timed GPU list:** `VICTORY_GPU_CSV` writes `frame,kind,queue,gpu_us,complete`. A
  list is counted toward the game frame that presents it. A pair of timestamps the card never
  finished writing becomes a row with `complete` 0, counted apart rather than dropped. The
  meter's lists all go to the direct queue, so `queue` is `direct`; the second queue's lists
  are not timed.
- **Refused residency waits:** `host::before_send` no longer ignores a failed `queue.Wait`. It
  logs the queue, its type, the requested fence value and the completed value. It also keeps
  the last eight residency waits, and the device-lost report prints them with the highest
  completed value seen before the loss. If the newest wait asked for more than any value ever
  completed, a paging signal never came.
- **The refresh bucket, split** (`refreshes per frame, taken apart`): time and count of clean
  checks, the updates (time summed over threads), the texture refreshes run beside them
  (summed over threads), and the wall time the submitting thread waits for the parallel
  passes.

**What the launcher fixes**

- **The CSV path.** The launcher used to set `VICTORY_BENCH_CSV` in the environment, and
  `victory play` clears it there. It now passes a unique absolute path for both CSVs through
  `--set`. It uses a CSV only if the file was made after that run started; otherwise it says
  the numbers fell back to the log's per-second lines.
- **The route.** A run is measured over its route: from the first present that begins 2 s of
  mostly 500+ draw frames, to the last such present. Every frame inside the route counts,
  whatever it drew, so a hitch on a low-draw frame cannot vanish. You can set the route by
  hand per run on RESULTS.
- **Cold vs warm.** The first N seconds of the route (cold caches) are counted apart from the
  warm rest.
- **Incomplete captures** are reported as incomplete: crashed runs, cut-off CSVs, and GPU
  lists that never finished.

## 2. The memory variants

| Variant | Switches (on top of the control) | Status |
|---|---|---|
| V0 HEAD | none | the control |
| **V1 exact ranges** | `VICTORY_EXACT_RUNS=1` (gap `VICTORY_EXACT_RUNS_GAP_KB`, default 64) | **built**, behind the switch |
| V2 exact ranges + change-driven invalidation | — | **designed, not built** (section 5) |

V1 changes three paths in `host.rs` `Batch`:

- **Pending refreshes** (`add`, `flush_one`, `flush`): each copy keeps sorted, disjoint
  runs, joined only within the gap. The clean check (`Shadow::nothing_new_with`, which walks
  every 4 KiB page's epoch) and the update run per run.
- **The submission's one write-watch question** (`copy_spans` → `watch::ask_once`): it asks
  about the runs, not each copy's lowest-to-highest span.
- **The refresh in front of the steps** (`front_runs_into`, `refresh_front_spans`): one
  entry per run, and "refreshed ahead" is recorded as runs, so a later add is skipped only if
  a run truly covered it.

The refreshes ahead of shader writes (`refresh_ahead`) keep their span: they refresh it
whole, so their record stays true.

- **Why:** two reads at the ends of the 174 MB heap made one clean check walk about 44,500
  pages. For memory that is not write-watched, `Shadow::update_free` copies the whole span on
  every refresh. Upstream PR 3650 (RTX 3080) found such spans naming 9.55 GB a frame, 9.50 GB
  of it unchanged.
- **Risk:** bytes in a gap no list asked for are no longer refreshed as a side effect. If
  anything read them, it was a bug the spans hid. Run `VICTORY_UPCOPY_CHECK=1` with V1 in a
  separate diagnostic run.
- **Tests:**
  - `vireon_nexus::ranges::run_tests`: distant reads with a dirty gap stay two runs; near and
    overlapping runs join; checked against a byte map.
  - `host.rs` `front_runs_take_what_the_spans_take_without_the_far_gaps`: the runs lie inside
    the spans, the far gap is left out, refreshes after a copy is given to shaders don't count,
    and a new part counts again.

## 3. The ledger (deferred readback; not wired into gameplay)

`vireon_nexus::ledger` now:

- versions every owed 4 KiB sub-page by the write that made it owed;
- has plans (`plan_cpu_access`, `plan_landing`) carry those versions;
- has completions (`landed`) clear only the sub-pages still at the planned version;
- leaves bytes owed when a copy fails or is never completed, including eager landings;
- keeps waits per queue at the highest fence covering any page.

Tests cover overlapping writes from two queues with independent fence values, an old
completion arriving after a newer write, a plan completed twice, a failed eager landing, and
two aliases landing once.

## 4. The GPU side: why indirect executions don't merge

`VICTORY_INDIRECT_AUDIT=1` is a diagnostic: it copies the binding at every indirect
execution. Two counters say more than before:

- **`draw::State` counts binding changes by kind:** graphics root constants, graphics other,
  compute root constants, compute other, and shared (pipeline, heaps).
- **Refusals re-checked by exact comparison.** Every execution the merger refuses for a
  binding change is compared, exactly and not by hash, with the previous execution's
  effective state: pipeline, heaps, the roots of its own kind, and vertex and index buffers
  for draws. The new line `indirect executions refused for a change of binding, looked at
  again …` sorts them into:
  - changes only of the other kind's bindings;
  - set and set back (A→B→A);
  - root constants only: the one difference a command signature can carry per record;
  - tables or root views differ;
  - pipeline, heaps or buffers differ.

The pre-push report counted 3,484 of 5,092 indirect executions refused for binding changes
and 11 for root constants alone. Extend the command signatures only if the audit shows
root-constants-only refusals in numbers worth it. Real resource hazards already show as
"after a binding that changed the list" (Unsettled) and "after a title call" (Between).
Descriptor content behind an unchanged table handle is not compared; the binding's epoch
already covers refreshes and state changes.

## 5. Not built yet, in order

1. **Variant 2: change-driven invalidation with demand records at list close.** When a list
   closes, record its exact demanded runs with mapping identity, mapping generation and
   destination backing. Full-overwrite elimination applies to exact buffer copies and clears
   only. At submission, intersect the demand with what changed for that destination since
   its last refresh, keyed on the write-watch results and page epochs it already has. Walk
   changed blocks when changes are sparse, and demanded runs when demand is smaller.
   Freshness is per destination, so a new mirror needs its first contents and one mirror's
   update doesn't refresh another. Split at remaps, generation changes, partial writes,
   unknown host calls and visibility barriers, and fall back to today's path on overflow or
   an alias it cannot see. The tests to write first: a write after list close, a remap at the
   same address, two mirrors consuming at different times, a partial overwrite, and
   failed or out-of-order completion.
2. **GPU-to-GPU handoffs (`VICTORY_CARD_FORWARD`)**, only where traces show a GPU write
   whose next observer is a GPU command.
3. **Command signatures with per-record root constants**, only if the audit justifies it.

## 6. Commands (PowerShell on the PC)

Build both programs:

```powershell
.\Build-VIREON.cmd
```

One warm-up and three interleaved trials of the control and V1. You play the route and quit
each time:

```powershell
.\scripts\vireon-trials.ps1 -Game "D:\path\to\your\dump\game_scarlett_master.exe" -Trials 3 -WarmUp -Res 1080to1440 -Dlss performance
```

The script writes `%LOCALAPPDATA%\vireon\trials\<time>\` with each trial's frame CSV, GPU
CSV, log and settings, then runs the summary, which writes `summary.md` in that folder.
Re-run the summary with another entry window:

```powershell
.\dist\VIREON\vireon.exe --summary "$env:LOCALAPPDATA\vireon\trials\<time>" --entry 30
```

Diagnostic runs, kept apart from timed ones:

```powershell
.\scripts\vireon-trials.ps1 -Game "<exe>" -Trials 1 -Variants ([ordered]@{ "exact-check" = @("VICTORY_EXACT_RUNS=1", "VICTORY_UPCOPY_CHECK=1") })
```

```powershell
.\scripts\vireon-trials.ps1 -Game "<exe>" -Trials 1 -Variants ([ordered]@{ "audit" = @("VICTORY_INDIRECT_AUDIT=1") })
```

A crash-diagnostics run needs the diagnostics build (`./build.sh --diag`, in
`dist\VIREON\diag\`):

```powershell
.\scripts\vireon-trials.ps1 -Victory .\dist\VIREON\diag\victory.exe -Game "<exe>" -Trials 1 -Variants ([ordered]@{ "dred" = @("VICTORY_D3D12_DRED=light") })
```

Launched directly vs through the launcher: run the control once with `vireon-trials.ps1` and
once from the launcher (ADVANCED: the same switches), then compare the two `summary.md` and
RESULTS rows. The launcher no longer repaints per line of output.

## 7. What to report per variant

- **Frames:** median, p95, p99; frames over 50 ms per minute; frames over 100 ms; the route's
  entry hitches apart.
- **CPU:** preparing ms (the frame-account line), and the refresh split: clean checks,
  updates, textures, wait.
- **GPU:** the card's median frame time from the GPU CSV, and its incomplete pairs.
- **Memory:** VRAM peak (the `memory now:` lines).
- **Health:** crashes (the log's device-lost line), and dropped draws or dispatches per frame.
- **Picture:** missing textures, hair and lighting, at the same route points.

**Decision:** keep a variant that saves 5 ms of CPU preparing in each of at least three pairs
(the summary says so pair by pair), and report how much of it reaches the median and p99 frame
time. Keep a smaller saving if it repeats and improves pacing (p99, frames over 50 ms).
Reject anything that adds crashes, dropped draws or picture errors.
