# VIREON launcher

A desktop launcher for the VIctory runtime (`victory.exe play`): pick your game folder and
picture settings, turn the runtime's memory experiments on in named sets, press **PLAY**,
and compare runs with each other afterwards.

It contains no game files and changes none. The only file outside its own folder it
writes is the F1 menu's `victory-settings.txt`, with the keys the menu itself writes, and
only while "Launcher choices override what the F1 menu saved" is on. Without this, a choice
made in the launcher would be overridden by an older one saved in F1.

## Get it

- **Build it:** `cd launcher` then `cargo build --release`. The program is
  `launcher\target\release\vireon.exe`.
- **From CI:** Actions → *Launcher* → the latest run → artifact `vireon-launcher`.

Put `vireon.exe` beside `victory.exe`, or anywhere and choose the runtime on the PLAY tab.

## Tabs

- **PLAY**: the one screen most players need.
  - **Game folder**: your own dump, with `game_scarlett_master.exe`.
  - **This PC**: the detected graphics card, video memory, RAM and threads, and a
    **Recommended settings** button. "Why these settings" explains each choice.
  - **Goal**: *Max FPS* (Series S profile, lowest scene size), *Balanced* (Series X at
    1440p with DLSS Balanced) or *Best picture* (DLSS Quality).
  - **Memory boost (NEXUS)**: the memory fixes that target the biggest bottleneck. These
    are: copy back only the changed 4 KiB, narrow memory-value waits, short pipeline
    waits, and refused shaders remembered. Also on low-RAM PCs: staging freed sooner. Also
    on 16 GB cards: write-combined copies in CPU-mapped VRAM.
  - **Frame generation**: 2x, on RTX cards.

  The first start applies the recommendation by itself.
- **RESULTS**: every run's numbers, read from its play log when the game closes:
  average fps, median and p99 frame time, hitches over 50 ms per minute, and whether
  the frame was CPU-bound (preparing submissions) or GPU-bound. Pick A and B to see the
  change. You can add older play logs by hand.
- **ADVANCED**: every setting and every experiment one by one, the presets, further
  `VICTORY_NAME=value` lines and the exact command line.

**No console window.** VIREON starts `victory.exe` without its console and shows a loading
screen instead. It shows the stage (downloading DLSS or FSR files when the settings need
them, building shaders on a new version's first start, starting the game), a progress bar
and the elapsed time. The runtime's output is under *Details*. At the game's first frame the
launcher minimises itself; when the game closes it comes back with the run's results.
Restarts made from the in-game F1 menu still open a PowerShell window of their own.

`vireon --start` opens the launcher and starts the game at once. The *Desktop shortcut*
button makes two shortcuts: "VIREON" and "VIREON Play" (which uses `--start`).
`vireon --play` starts the game with no window at all.

Settings and history are kept in `%LOCALAPPDATA%\vireon`.
