# The NEXUS-A hang: root cause and fix

## What happened

On 2026-12-01, every run with `VICTORY_SUB_PIECES=1` (NEXUS-A) ended in `0x887A0006`
(device hung) within about 20 s of entering the world, and the PC froze while Windows reset the
card. That was 05:20, 16:51, 17:04 and 17:09. The one run without NEXUS-A (04:32) didn't hang.
A later run with only NEXUS-A turned off didn't hang either.

## The cause

`CARD_COMPARE_SUB` and `CARD_COMPARE_BATCH_SUB` (`crates/victory-gpu/src/host.rs`) guarded each
load with a select:

```hlsl
uint4 v3 = at + 3072u < hi ? now.Load4(at + 3072u) : uint4(0u, 0u, 0u, 0u);
```

The system's compiler (FXC, `cs_5_1`, which `hlsl::compile_for` tries first) evaluates both sides
of `?:`, so every load ran. For the last piece of a copy, that read up to 64 KiB past the end of
the buffer.

`now` is a root shader resource view, which the card doesn't bound-check. Where something
happened to be mapped past the buffer, the value was read and thrown away. This is why the WARP
test passed. Where nothing was mapped, the card took a page fault, which NVIDIA reports as a
device hang. The world-entry timing fits: copies are made and freed by the thousand there, so
whatever follows a buffer in memory keeps changing.

The original `CARD_COMPARE` uses bounded loops (`at < hi`) and never loads past `hi`.

## A second bug found on the way

The shader widens a piece to 16 bytes at both ends. So a copy whose start is not a multiple of 16
has pieces of 64 KiB **and 16 bytes** as hashed. The original shader hashed those 16 bytes; the
sub-page version stopped at 16 × 4 KiB. A card write to a piece's last bytes was never flagged,
and it never reached title memory.

## The fix

- **Loads:** inside a real `[branch] if (a < hi)`, at `min(a, hi - 16)`, so no compiler or
  hoisting can read past `hi`.
- **The tail:** sub-page 15 takes one step more (`k = 64`), and the CPU reference
  (`vireon_nexus::subpiece::sub_hashes`) takes it too. `sub_runs` already extends the last
  sub-page's fetch to the end of the piece.
- **Tests:**
  - `host::no_load_in_a_select`: no compare shader loads on a side of `?:`.
  - `vireon_nexus::subpiece::the_tail_past_64_kib_is_the_last_sub_pages`.
  - The WARP test `warp_sub_compare_matches_the_cpu_reference` now runs at a skew of 4096 and of
    8. At 8 it checks the tail write flags sub-page 15, and it compares every mask with the CPU
    reference.

NEXUS-A stays **off by default**: High risk in the launcher, not in BOOST, not in the trials
control. That holds until one run with it on survives the world. To test it:

```powershell
.\scripts\vireon-trials.ps1 -Game "<exe>" -Trials 1 -Variants ([ordered]@{ "nexus-a" = @("VICTORY_SUB_PIECES=1", "VICTORY_D3D12_DRED=light") })
```

## Also in this change

- **Crash reports name the hung work.**
  - `VICTORY_D3D12_DRED=light` and `=faults` now work in the normal build, not only the
    diagnostics one. The launcher's ADVANCED tab has it as "Crash trace".
  - When the copy-back thread finds the device lost, which is where every hang of 2026-12-01
    was found, the log now lists the flights in the air, their lists, the pipelines they bind,
    and the device-removed data.
- **Refreshes, longest first** (`VICTORY_LONGEST_FIRST`, on). A parallel pass hands out
  refreshes in order, and a nested split inside one runs inline. So one long refresh taken last
  left the submitting thread waiting while the other threads idled. The logs showed 10–34 ms of
  waiting for 3–5 ms of work per thread. The pass now starts the longest ones first. The frame
  line reports how much of the wait was the single longest update. If that stays large, big
  ranges need splitting next.
- **Inside each update:** a new line splits the time into asking the write watch, walking and
  copying stale pages, and whole copies of unwatched memory.
- **Launcher:**
  - "Clean green specks off foliage" (`VICTORY_AMBIENT_CHROMA_SCRUB=1`, upstream's fix for the
    acid-green speckles on leaves) is now in the recommended set.
  - Series S is back on Max FPS.
  - The game runs at Normal priority.

## Still open (not NEXUS-A)

- **Black squares in trees:** not identified. NaN colours are already scrubbed
  (`VICTORY_NAN_SCRUB=1`), so it is more likely leaves drawn from missing or stale data.
- **Hard shadow edges on faces:** possibly the game's own sun shadow, possibly missing
  ray-traced light (the ambient stand-ins are on). Not investigated.
