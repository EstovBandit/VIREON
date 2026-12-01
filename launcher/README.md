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

- **PLAY**: game folder (your own dump, with `game_scarlett_master.exe`), runtime, data
  and cache folders, console profile, resolution or Series S scene height, DLSS, frame
  generation and its type, frame cap, process priority, shader preload.
- **MEMORY · NEXUS**: presets of existing runtime switches.
  - *Shipped*: the fork's tested settings.
  - *Steady*: Shipped plus short pipeline waits.
  - *NEXUS*: Steady plus one-sided copies in CPU-mapped VRAM and texture levels on demand.
  - *Custom*: pick experiments one by one.

  Each experiment shows its risk, its switch and the source that explains it. Further
  `VICTORY_NAME=value` lines win over the preset. The exact command line is shown at the
  bottom.
- **RUNS & COMPARE**: every run's numbers, read from its play log when the game closes:
  average fps, median and p99 frame time, hitches over 50 ms per minute, and whether
  the frame was CPU-bound (preparing submissions) or GPU-bound. Pick A and B to see the
  change. You can add older play logs by hand. The first 30 s of each run (loading) are
  left out by default.
- **GUIDE**: how to find your fastest safe settings.

`vireon --play` starts the game with the saved settings without opening the window. The
*Desktop shortcut* button makes two shortcuts: "VIREON" and "VIREON Play".

Settings and history are kept in `%LOCALAPPDATA%\vireon`.
