# What VIREON takes from lobomfz/VIctory-xmem, and what it can't

[VIctory-xmem](https://github.com/lobomfz/VIctory-xmem) runs VIctory on Linux with an AMD card
(about 44 fps at 1080p on an RX 9070 XT). It was read at `f7f0360` on 2026-12-01.

## Its main idea: not portable to an NVIDIA card on Windows

xmem's speed comes from a patched RADV driver (Mesa). The driver maps the title's memory
straight into the GPU, as the console's one memory is, so nothing is copied each frame. It also
moves pages between RAM and VRAM by how hot they are (`VICTORY_PAGES`). The driver interface it
uses (`um.rs`, the `MEMORY_ALIAS_INFO_RADV` structure) exists only in that patched Mesa build.
NVIDIA's Windows driver has no such interface.

The nearest thing on Windows is `OpenExistingHeapFromAddress` and
`OpenExistingHeapFromFileMapping`. Upstream already has it in `inplace.rs` (`VICTORY_INPLACE`,
`VICTORY_INPLACE_VIEW`, both off). The GPU then reads the title's bytes in place, but over
PCIe (about 25 GB/s on the RTX 3080) instead of from its own memory (760 GB/s). The heap also
locks its pages: the title can't free or protect them while it stands. It's a tool for small,
hot, CPU-and-GPU-shared buffers, not for the whole heap.

## Ported

| xmem | VIREON | Why |
|---|---|---|
| `VICTORY_KEEP_GPU_WRITTEN` (per-subresource `GpuWritten`, decided at submission) | `texture.rs` `GpuWritten`, `HostList::note_gpu_written`, `PreludeUpload::finish_refresh`; **on by default** (`=0` rolls back; launcher entry) | VIREON's rule was per texture. Once any list anywhere recorded a GPU copy into a texture, its uploads stopped for good, so levels the GPU never wrote stayed blank. The submission-time recheck also dropped uploads whose lists ran *before* the copy. Now only the levels written by lists submitted earlier are kept; the title's other levels are uploaded. |
| `VICTORY_HANG_WATCH_S` (stack dump when frames stop) | `apps/victory/src/run.rs` `hang_watch`. The diagnostics build prints the stacks; the normal build logs the stall. New: `VICTORY_HANG_EXIT_S` ends the process (launcher: "Close the game if it stops for 2 minutes", in the recommended set) | The runtime quiets the title's own watchdog, so a real hang stood frozen. |
| xmem's `GpuWritten` tests | `texture.rs` `gpu_written_tests` (run in CI) | A bake recorded later and submitted first; a texture streamed bigger; layers, planes and more than 64 subresources. |

## Not ported, and why

- **`VICTORY_PAGES`, `VICTORY_CARD_PULL`, `VICTORY_PAGES_SEEN`:** these need the title's memory to
  be the GPU's (the patched driver).
- **`VICTORY_POOL_MOVE`** (draining texture blocks under VRAM pressure): the 17:04 log has 33 MB
  free in texture blocks with a 34 MB widest range, so the blocks are full, not fragmented.
  There is nothing to drain.
- **`VICTORY_NATIVE_COMPUTE`, `VICTORY_NATIVE_GRAPHICS`:** these are the title's own pipeline
  formats (`0x1c8`), from a different code lineage with its own translator paths. Too large to
  carry without a way to run the game here.
- **FSR 4, the AMD frame generation and the UI plane:** AMD-specific, or covered by DLSS here.

## Other changes in this round

- **Refresh reads:** `Shadow::take` reads title memory 64 KiB per call instead of 4 KiB. A
  whole send now reads straight into the copy's CPU side, once, instead of through a buffer page
  by page.
- **Measurement:**
  - A new line splits the submitting thread's "copies in the card's memory" (6–10 ms a frame in
    the logs) into: declaring the views shaders pick, planning the compare and the sends, and
    the rest.
  - With last round's "host copies' updates … inside" and "longest single update" lines, the
    next log says where the CPU time goes.
- **Launcher, risk notes corrected:** two presents in flight and residency without waiting are
  now Medium. They were blamed for the hangs, which were NEXUS-A's. Texture levels on demand
  stays High for its texture breakage, not for a hang.

## What the white blocks most likely are

The runtime's stand-in for a texture that isn't uploaded yet is grey (`0x80`); in bright sun
that reads as white. Two causes fit:

1. **Levels that were never uploaded:** levels of textures the GPU copied into. This is the
   rule fixed above.
2. **Textures waiting during a spike:**
   - At world entry, 8,648 textures were waiting and 13,422 were passed over because their
     memory wasn't mapped yet.
   - In play the queue keeps up within two frames (17:04: 1,505 due, the oldest 2 frames old).
   - The texture pass costs about a quarter of a CPU core (1,247 ms in 5 s), and the submitting
     thread is the bottleneck: the card is idle about half of each frame.

## Next, by what the next log says

- If `asking the write watch` dominates the updates: widen the submission's one ask
  (`ask_once`) to cover them.
- If `walking and copying stale pages` dominates: look for page faults on title memory, and
  join stale pages into fewer copies.
- If `planning the compare and the sends` dominates: cache each copy's piece runs between
  submissions.
- If the `longest single update` is most of the wait: split big ranges across threads (the
  nested split inside a pass runs inline today).
