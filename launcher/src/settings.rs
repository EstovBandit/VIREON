//! What the launcher remembers, and how it becomes a start of `victory.exe play`.
//!
//! Two facts of `victory play` shape this file (`apps/victory/src/play.rs`, `settings`):
//!
//! - The F1 menu's saved choices (`VICTORY_MENU_*` in `victory-settings.txt`) win over the
//!   command line for console, resolution, DLSS, frame generation and the frame cap. So the
//!   launcher writes those keys into the file before a start (unless told not to), otherwise
//!   a choice made here would be silently overridden by an older one made in F1.
//! - Every other `VICTORY_*` variable in the environment is cleared at a start, except a
//!   short list of paths. Switches therefore travel as `--set NAME=VALUE`, which wins over
//!   both the built-in settings and the menu file.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Console {
    SeriesX,
    SeriesS,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Res {
    Native1440,
    Up1080To1440,
    Uhd4k,
}

impl Res {
    pub const ALL: [Res; 3] = [Res::Native1440, Res::Up1080To1440, Res::Uhd4k];
    pub fn arg(self) -> &'static str {
        match self {
            Res::Native1440 => "1440",
            Res::Up1080To1440 => "1080to1440",
            Res::Uhd4k => "4k",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Res::Native1440 => "1440p native (Series X profile)",
            Res::Up1080To1440 => "1080p scene, upscaled to 1440p",
            Res::Uhd4k => "4K output (the title's stock size)",
        }
    }
}

/// Series S scene heights the F1 menu offers.
pub const S_HEIGHTS: [(&str, &str); 4] =
    [("720", "720p (native S)"), ("626", "626p"), ("540", "540p"), ("360", "360p (fastest)")];

pub const DLSS: [(&str, &str); 6] = [
    ("off", "Off (the title's own upscaling)"),
    ("dlaa", "DLAA (native resolution)"),
    ("quality", "Quality (scene at 67%)"),
    ("balanced", "Balanced (scene at 58%)"),
    ("performance", "Performance (scene at 50%)"),
    ("ultraperformance", "Ultra performance (scene at 33%)"),
];

pub const FG_TYPES: [(&str, &str); 4] = [
    ("auto", "Auto (DLSS FG on RTX 40/50, else FSR 3)"),
    ("dlss", "DLSS frame generation"),
    ("fsr", "AMD FSR 3 frame generation"),
    ("fsr4", "FSR 4 (experimental, 2x at most)"),
];

pub const FPS: [(u32, &str); 5] =
    [(30, "30 fps (the title's own rate)"), (40, "40 fps"), (60, "60 fps"), (120, "120 fps"), (1000, "Uncapped")];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Priority {
    Normal,
    AboveNormal,
    High,
}

impl Priority {
    pub const ALL: [Priority; 3] = [Priority::Normal, Priority::AboveNormal, Priority::High];
    pub fn label(self) -> &'static str {
        match self {
            Priority::Normal => "Normal",
            Priority::AboveNormal => "Above normal",
            Priority::High => "High",
        }
    }
    /// The Windows process creation flag for this class.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn creation_flag(self) -> u32 {
        match self {
            Priority::Normal => 0x0000_0020,      // NORMAL_PRIORITY_CLASS
            Priority::AboveNormal => 0x0000_8000, // ABOVE_NORMAL_PRIORITY_CLASS
            Priority::High => 0x0000_0080,        // HIGH_PRIORITY_CLASS
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Low,
    Medium,
    High,
    Diagnostic,
}

impl Risk {
    pub fn label(self) -> &'static str {
        match self {
            Risk::Low => "LOW RISK",
            Risk::Medium => "MEDIUM RISK",
            Risk::High => "HIGH RISK",
            Risk::Diagnostic => "DIAGNOSTIC",
        }
    }
}

/// One memory or pacing experiment: runtime switches, off in its shipped settings. Each names
/// the section of `docs/unified-memory-audit.md` (or the source) that says what it does and
/// what is known about it. Those marked VIREON are new in this fork and not yet run in the
/// game; the rest already existed upstream.
pub struct Experiment {
    pub id: &'static str,
    pub title: &'static str,
    pub switches: &'static [(&'static str, &'static str)],
    pub risk: Risk,
    pub what: &'static str,
    pub source: &'static str,
}

pub const EXPERIMENTS: &[Experiment] = &[
    Experiment {
        id: "sub_pieces",
        title: "NEXUS-A: copy back only what changed",
        switches: &[("VICTORY_SUB_PIECES", "1")],
        risk: Risk::High,
        what: "The GPU's change check works in 4 KiB sub-pages instead of 64 KiB pieces, and only the changed \
               sub-pages cross the bus back to the CPU. The fork measured 98 MB fetched a frame to put 16 MB; \
               this goes after the difference. Its first version hung the card at world entry in every run \
               (its shader read past the end of a copy's buffer); fixed since, but not yet confirmed in the \
               game, so it is off until a run with it holds.",
        source: "VIREON NEXUS-A; audit 3.6 U6 (host.rs CARD_COMPARE_SUB)",
    },
    Experiment {
        id: "chroma_scrub",
        title: "Clean green specks off foliage",
        switches: &[("VICTORY_AMBIENT_CHROMA_SCRUB", "1")],
        risk: Risk::Low,
        what: "Removes the acid-green and electric-cyan specks that unbuilt or stale light probes leave on \
               leaves and bushes, keeping daylight, sky, water and plant colours.",
        source: "upstream VICTORY_AMBIENT_CHROMA_SCRUB (README)",
    },
    Experiment {
        id: "pipeline_wait",
        title: "Short pipeline waits",
        switches: &[("VICTORY_PIPELINE_WAIT_MS", "50")],
        risk: Risk::Low,
        what: "A frame waits at most 50 ms (instead of 500) for pipelines still being built. Fewer \
               200 ms+ hitches while the world streams in; a new object can appear a frame or two late.",
        source: "audit 7.2 item 2 (pipeline/make.rs wait_budget)",
    },
    Experiment {
        id: "windows_bar",
        title: "Windows in CPU-mapped VRAM (10-12 GB cards)",
        switches: &[("VICTORY_WINDOWS_BAR_MB", "2048")],
        risk: Risk::Medium,
        what: "Copies of title memory outside buffers live once, in card memory the CPU writes through \
               Resizable BAR. Needs GPU upload heaps (Windows 11 24H2 or later, Resizable BAR on): on Windows 10 \
               it does nothing (the 2026-12-01 log: \"card memory the CPU maps supported=false\", 0 MB placed). \
               On a 10-12 GB card it competes with textures.",
        source: "audit 3.6 U3; shadow.rs window_mapped_most (RTX 5080: lists 26 ms instead of 29)",
    },
    Experiment {
        id: "screen_wait",
        title: "Short screen-pass waits",
        switches: &[("VICTORY_SCREEN_WAIT_MS", "250")],
        risk: Risk::Medium,
        what: "Full-screen passes wait at most 250 ms for their pipeline (instead of 10 s). The 2026-12-01 log \
               had such waits up to 2,921 ms: multi-second hitches. A pass still being built is skipped for \
               those frames, so lighting or post-processing can be missing briefly on first sight.",
        source: "pipeline/make.rs screen_budget",
    },
    Experiment {
        id: "wc_bar",
        title: "Write-combined buffers in CPU-mapped VRAM",
        switches: &[("VICTORY_WC_BAR", "1")],
        risk: Risk::Medium,
        what: "Buffers the title only writes get one copy in card memory the CPU maps: no CPU side, no \
               hashes, no compare. Needs GPU upload heaps (Windows 11 24H2 or later, Resizable BAR on); on \
               Windows 10 it does nothing. No in-game result recorded yet.",
        source: "audit 3.6 U3; shadow.rs (VICTORY_WC_BAR)",
    },
    Experiment {
        id: "levels_on_demand",
        title: "Texture levels on demand",
        switches: &[("VICTORY_LEVELS_ON_DEMAND", "1")],
        risk: Risk::High,
        what: "Streamed textures take card memory only for the mip levels the title holds (3 GB less VRAM at \
               one point). Breaks textures today: in the 2026-12-01 log 1,041 uploads left a held level without \
               memory and 298 were recorded again; foliage flickered in 2026-11-28 runs. (Not the cause of the \
               2026-12-01 GPU hangs: those were NEXUS-A's; the 04:32 run had this on for 78 s of play.)",
        source: "audit 5.1; tiles.rs",
    },
    Experiment {
        id: "two_frames",
        title: "Two presents in the air",
        switches: &[("VICTORY_SUBMIT_FRAMES", "2")],
        risk: Risk::Medium,
        what: "Lets the next frame's submissions start while the last present is still queued. Can hide \
               preparing time behind the card (the logs have the card idle half of each frame, waiting for \
               the CPU); adds a frame of latency and memory in flight. Blamed for the 2026-12-01 GPU hangs \
               at first; those were NEXUS-A's. Not yet run without it.",
        source: "audit 4.2 (queue/behind.rs)",
    },
    Experiment {
        id: "cache_refusals",
        title: "Remember refused shaders",
        switches: &[("VICTORY_CACHE_REFUSALS", "1")],
        risk: Risk::Low,
        what: "A shader the translator cannot translate is noted in the shader cache, so later starts don't run \
               it through the whole retry cascade again. A new translator or setting asks again; CLEAR SHADER \
               CACHE in F1 forgets them.",
        source: "VIREON; audit 7.2 cause 4 (shader_cache.rs)",
    },
    Experiment {
        id: "exact_runs",
        title: "Exact refresh runs (variant 2)",
        switches: &[("VICTORY_EXACT_RUNS", "1")],
        risk: Risk::Medium,
        what: "A submission refreshes each copy of game memory over the exact runs its lists read, joined \
               only within 64 KiB, instead of one span from the lowest byte read to the highest. The clean check \
               and the write-watch question cost the span's length (two reads at the ends of a 174 MB heap walk \
               44,500 pages). Bytes between runs are no longer refreshed as a side effect: check a run with \
               \"Verify copies sent to the card\" separately.",
        source: "VIREON; upstream PR 3650 (host.rs Batch)",
    },
    Experiment {
        id: "value_wait_narrow",
        title: "Narrow memory-value waits",
        switches: &[("VICTORY_VALUE_WAIT_NARROW", "1")],
        risk: Risk::Medium,
        what: "When the title's GPU work waits for a value in memory, wait only for the submissions in the air \
               that may write it, not for all of them. Aims at the submitting thread's stalls. New in VIREON, \
               not yet run in the game.",
        source: "VIREON; audit 4.3 item 3 (host.rs late_met)",
    },
    Experiment {
        id: "settle_unlocked",
        title: "Settle without the submission lock",
        switches: &[("VICTORY_SETTLE_UNLOCKED", "1")],
        risk: Risk::Medium,
        what: "A wait for GPU results to land (a present, a fence, a memory value) no longer holds the lock \
               the submitting thread needs, so it keeps preparing the next frame meanwhile. The submitting \
               thread is the measured bottleneck. Upstream switch, off by default, no game result recorded.",
        source: "audit 4.2 (host.rs settle_unlocked)",
    },
    Experiment {
        id: "staging_idle",
        title: "Release texture staging sooner (RAM)",
        switches: &[("VICTORY_STAGING_IDLE_MS", "3000")],
        risk: Risk::Low,
        what: "Texture staging copies unused for 3 s are freed (otherwise 2-10 s, or 300 s on a PC with room). \
               Staging held 2.1-5.2 GB in long runs; costs a re-upload when a texture comes back into view.",
        source: "VIREON; audit 5.3 (texture.rs let_go_idle)",
    },
    Experiment {
        id: "resident_later",
        title: "Make memory resident without waiting",
        switches: &[("VICTORY_RESIDENT_LATER", "1")],
        risk: Risk::Medium,
        what: "New card memory is paged in by the system in the background (EnqueueMakeResident); the GPU queue \
               waits on Windows' fence for it. Tried 2026-12-01 05:20: it added 888 ms of CPU waits and 609 GPU \
               queue waits. Cleared of the GPU hangs: the 16:51 report showed every paging signal arrived, and \
               the hangs were NEXUS-A's.",
        source: "host.rs (VICTORY_RESIDENT_LATER)",
    },
    Experiment {
        id: "raymiss_keep",
        title: "Lighting test: keep the reflections' miss pass",
        switches: &[("VICTORY_RAYMISS_KEEP", "1")],
        risk: Risk::Diagnostic,
        what: "Runs the reflections' miss program the fork leaves out (it gives unresolved rays the sky's \
               light: white grain on floors). For telling whether wrong lighting comes from that omission.",
        source: "draw.rs (VICTORY_RAYMISS_KEEP)",
    },
    Experiment {
        id: "streamline_present",
        title: "Streamline's own present hook",
        switches: &[("VICTORY_STREAMLINE_PRESENT", "1")],
        risk: Risk::Low,
        what: "With DLSS upscaling on and frame generation off: lets Streamline see each present. The \
               2026-12-01 log warned \"presentCommon() was not observed\". Check the warning clears and memory \
               stays flat on a long drive.",
        source: "streamline.rs (present_hook)",
    },
    Experiment {
        id: "shader_opt_445",
        title: "Hair A/B: shader integer folds off",
        switches: &[("VICTORY_SHADER_OPT", "445")],
        risk: Risk::Diagnostic,
        what: "Leaves out the translator's whole constant-and-identity pass. VIREON already drops the one \
               fold upstream #4567 traced spiky hair to; this is the wider A/B if hair is still wrong. \
               Builds every shader again (its own cache key).",
        source: "upstream PR #4567; emit/bitcode/opt.rs",
    },
    Experiment {
        id: "cap_free_blocks_off",
        title: "Rollback: old texture cap accounting",
        switches: &[("VICTORY_CAP_FREE_BLOCKS", "0")],
        risk: Risk::Diagnostic,
        what: "Puts back the accounting that counted free texture-block memory as other card memory and \
               refused nearly every new texture (59,900 in 5 s in the 2026-12-01 log). Only to compare.",
        source: "VIREON; resource.rs dynamic_texture_cap",
    },
    Experiment {
        id: "hang_exit",
        title: "Close the game if it stops for 2 minutes",
        switches: &[("VICTORY_HANG_EXIT_S", "120")],
        risk: Risk::Low,
        what: "The runtime turns the game's own 30 s watchdog off (a long shader build can stall frames and \
               come back), so a run that really hangs stood frozen. With this, once no frame has begun for \
               120 s the process ends and frees the PC; the log says so. Not before the first frame.",
        source: "VIREON hang watch, after lobomfz/VIctory-xmem VICTORY_HANG_WATCH_S",
    },
    Experiment {
        id: "keep_gpu_written_off",
        title: "Rollback: whole-texture rule for GPU-written textures",
        switches: &[("VICTORY_KEEP_GPU_WRITTEN", "0")],
        risk: Risk::Diagnostic,
        what: "Puts back the old rule: a texture the GPU copied into is never uploaded again, every level of it. \
               The new one (from lobomfz/VIctory-xmem) keeps only the levels the GPU wrote and still uploads the \
               title's other levels, which the old rule left blank. Only to compare.",
        source: "VIREON texture.rs GpuWritten",
    },
    Experiment {
        id: "crash_trace",
        title: "Crash trace (which GPU command hung)",
        switches: &[("VICTORY_D3D12_DRED", "light")],
        risk: Risk::Diagnostic,
        what: "D3D12's device-removed data: if the card hangs or faults, the log names the command it stopped \
               at, the shaders the lists bound, and the address it faulted on. Costs a little CPU per command; \
               turn it on for a run after a crash.",
        source: "host.rs dred_light (now in the normal build, not only diagnostics)",
    },
    Experiment {
        id: "indirect_audit",
        title: "Audit refused indirect merges",
        switches: &[("VICTORY_INDIRECT_AUDIT", "1")],
        risk: Risk::Diagnostic,
        what: "For every indirect execution refused for a binding change, compares the exact state it binds \
               with the previous one: other kind's changes only, set and set back, root constants only, tables \
               or views, pipeline or buffers. A copy of the binding per execution: for measuring, not play.",
        source: "VIREON; draw.rs audit_indirect, indirect/merge.rs",
    },
    Experiment {
        id: "gpu_profile",
        title: "GPU profile: which passes take the card's time",
        switches: &[("VICTORY_CARD_METER_PIPELINES", "1"), ("VICTORY_BARRIER_STATS", "1"), ("VICTORY_POOL_STATS", "1")],
        risk: Risk::Diagnostic,
        what: "Times the card pipeline by pipeline inside the game's lists, and counts the barriers the layer \
               records, with how many full GPU drains the game's UAV barriers cost and how many are provably \
               unneeded. The 2026-12-02 gameplay log was limited by the card (22 to 42 ms of the game's lists \
               a frame at 540p, the queue never empty): this names the passes to make faster. It also counts \
               how full the texture blocks are: that log had about 2 GB free inside them while buffer copies \
               were held to 1.7 GB on the card. Two more timestamps per pipeline change: for one measuring run.",
        source: "VIREON; cardmeter.rs begin_named, barstat.rs, pool.rs VICTORY_POOL_STATS",
    },
    Experiment {
        id: "nested_split",
        title: "Split the biggest buffer copy across threads",
        switches: &[("VICTORY_NESTED_SPLIT", "1")],
        risk: Risk::Medium,
        what: "The largest single copy of each refresh (the game's 174 MB heap) is cut into parts that the \
               helper threads copy together, instead of one thread doing it while the others wait. In the \
               2026-12-02 log the submitting thread waited 4.3 ms a frame for that one copy. New in VIREON: \
               tested on its own, not yet in the game.",
        source: "VIREON; shadow.rs nested_split, part_jobs",
    },
    Experiment {
        id: "card_buffers_more",
        title: "More buffer copies in video memory (2.5 GB)",
        switches: &[("VICTORY_CARD_BUFFERS_MB", "2560")],
        risk: Risk::Medium,
        what: "Buffer copies may take 2.5 GB of video memory instead of about 1.6 GB (18 % of the budget). In \
               the 2026-12-02 log 1.7 GB of the game's 4.8 GB of copies were in video memory and the rest were \
               read by the card across PCIe (about 25 GB/s against 760), with the card the bottleneck. Takes \
               room from textures (8.5 of 9 GB in use): if textures go blurry or blank, or the game stutters \
               as memory pages, turn it off.",
        source: "shadow.rs default_card_limits_mb, VICTORY_CARD_BUFFERS_MB",
    },
    Experiment {
        id: "fast_helpers",
        title: "Refresh helpers on the fast cores",
        switches: &[("VICTORY_FAST_CORES", "2")],
        risk: Risk::Low,
        what: "The threads the submitting thread shares its copies with are kept on the fast (performance) \
               cores, as the submitting thread already is. On Windows 10 the scheduler does not tell a hybrid \
               Intel processor's performance and efficiency cores apart well; in the 2026-12-02 log the \
               submitting thread waited 6.65 ms a frame for those helpers. Only where the threads run changes.",
        source: "cores.rs VICTORY_FAST_CORES (stage 2: shadow.rs victory-wide, land.rs)",
    },
    Experiment {
        id: "uav_defer",
        title: "Skip GPU drains that provably wait for nothing",
        switches: &[("VICTORY_UAV_DEFER", "1")],
        risk: Risk::High,
        what: "Each of the game's full waits for shader writes drains the whole card. This records each wait at \
               the next command instead, and leaves it out when that command is a compute pass that provably \
               touches nothing written since the last wait. Anything not understood (a draw, a copy, an indirect \
               execution, bindings it cannot read) keeps the wait. New in VIREON, not yet run in the game: \
               if anything flickers, renders wrong or the game hangs, turn it off. The log's \"deferred GPU \
               waits\" line says how many were left out.",
        source: "VIREON; uavdefer.rs, list/thin.rs translate",
    },
    Experiment {
        id: "sampler_variants",
        title: "Shadow and hair sampler fix",
        switches: &[("VICTORY_SAMPLER_VARIANTS", "1")],
        risk: Risk::Medium,
        what: "The console picks a comparison or a plain sampler by the instruction; the host has to guess it \
               from the sampler's own setting, and a wrong guess shows as blocky or missing shadows and hair. \
               With this, comparison reads (shadow maps, hair) get the comparison sampler and every other read \
               the plain one. Checked on WARP in CI. The shaders are translated again the first time it is on: \
               expect stutter until the cache fills. If the log says \"a sampler heap too large for comparison \
               variants\", turn it off.",
        source: "VIREON; sampler.rs, victory-shader emit/shader.rs sampler_variants",
    },
    Experiment {
        id: "pool_small",
        title: "Pack small textures tighter (frees video memory)",
        switches: &[("VICTORY_POOL_SMALL", "1")],
        risk: Risk::High,
        what: "Textures of 64 KB or less are placed at 4 KB steps in the texture blocks instead of 64 KB steps. \
               On an RTX 2060 (Series S) this alone took 10 fps to 12.5-13 and about 800 MB off the card. The \
               2026-12-02 log had the card's memory at 8.5 of 9.0 GB, 43,000 textures made from their small \
               levels for want of room, and 2 GB free inside the blocks. Off by default since 2026-11-28 because \
               trees flashed in and out with it: watch the trees, and turn it off if they flash.",
        source: "play.rs VICTORY_POOL_SMALL; pool.rs small_placement",
    },
    Experiment {
        id: "narrow_barriers",
        title: "Narrow GPU barriers",
        switches: &[("VICTORY_NARROW_BARRIERS", "1")],
        risk: Risk::Medium,
        what: "The game's buffer barriers wait only for the buffers they name, and transitions of read-only \
               buffers are skipped, instead of a full GPU drain each time. Fewer stalls on the card if the \
               game issues many such barriers (the GPU profile above counts them); if surfaces flicker or \
               geometry breaks, turn it off.",
        source: "upstream VICTORY_NARROW_BARRIERS (host/place.rs); the F1 menu's NARROW GPU BARRIERS",
    },
    Experiment {
        id: "fetch_check",
        title: "Check copy-backs for torn reads",
        switches: &[("VICTORY_FETCH_CHECK", "1")],
        risk: Risk::Diagnostic,
        what: "Hashes each piece fetched on the copy queue to catch bytes a later submission wrote \
               mid-copy. Costs 3-4 ms per 96 MB; use it to test whether a glitch is a torn copy-back.",
        source: "audit 3.6 U6; host/torn.rs",
    },
    Experiment {
        id: "upcopy_check",
        title: "Verify copies sent to the card",
        switches: &[("VICTORY_UPCOPY_CHECK", "1")],
        risk: Risk::Diagnostic,
        what: "Compares what was sent up against title memory at rest. Slow; for judging whether a memory \
               experiment above is correct, not for play.",
        source: "audit 3.6 U2; host/upcheck.rs",
    },
];

/// A named set of experiments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    Shipped,
    Steady,
    Nexus,
    /// VIREON: the speed candidates from the 2026-12-02 gameplay log.
    Speed,
    /// VIREON: Speed's best gameplay and NEXUS's best cutscenes, without Speed's texture-room cost.
    SpeedNexus,
    /// VIREON: Speed and the two riskier GPU-side candidates.
    SpeedPlus,
    /// VIREON: the shipped settings with the GPU profile, for one measuring run.
    Profile,
    Custom,
}

impl Preset {
    pub const ALL: [Preset; 8] = [
        Preset::Shipped,
        Preset::Steady,
        Preset::Nexus,
        Preset::Speed,
        Preset::SpeedNexus,
        Preset::SpeedPlus,
        Preset::Profile,
        Preset::Custom,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Preset::Shipped => "Shipped",
            Preset::Steady => "Steady",
            Preset::Nexus => "NEXUS",
            Preset::Speed => "Speed",
            Preset::SpeedNexus => "Speed + NEXUS (untested)",
            Preset::SpeedPlus => "Speed+ (risky)",
            Preset::Profile => "GPU profile",
            Preset::Custom => "Custom",
        }
    }
    pub fn blurb(self) -> &'static str {
        match self {
            Preset::Shipped => "Exactly the fork's tested settings. The baseline every other run is compared with.",
            Preset::Steady => "Shipped + short pipeline waits + remembered shader refusals: aims at the long hitches first.",
            Preset::Nexus => "Steady + copy back only what changed + narrow value waits + settle without the \
                              lock + staging freed sooner. Every fix aimed at the submitting thread; none \
                              of the ones known to break textures.",
            Preset::Speed => "Recommended + the speed candidates the 2026-12-02 log points at: the biggest buffer copy split \
                              across threads, more buffer copies in video memory, narrow GPU barriers, exact refresh \
                              runs, refresh helpers on the fast cores. 2026-12-03: the best gameplay so far (25-28 fps), \
                              but textures glitched as new things loaded: video memory was full and new textures \
                              waited, the cost the bigger buffer allowance warns of.",
            Preset::SpeedNexus => "Speed's gameplay set and NEXUS's cutscene set together (2026-12-03: Speed 25-28 fps \
                                   in gameplay, NEXUS 38-43 in cutscenes), without Speed's bigger buffer allowance, \
                                   which left new textures waiting for video memory. Try this one next.",
            Preset::SpeedPlus => "Speed + GPU drains left out where provably needless + small textures packed \
                                  tighter (more video memory; trees flashed with it in November). The riskiest \
                                  set: 18-20 fps in gameplay on 2026-12-03, with the GPU profile's timing then in \
                                  it too; now without it, so its two own entries are measured alone.",
            Preset::Profile => "Recommended + the GPU profile: which passes take the card's time, and how many full GPU \
                                drains the game's barriers cost. For one measuring run; send the log.",
            Preset::Custom => "Pick experiments one by one below.",
        }
    }
    /// The experiments this preset turns on (Custom: none of its own).
    pub fn experiments(self) -> &'static [&'static str] {
        match self {
            Preset::Shipped | Preset::Custom => &[],
            Preset::Steady => &["pipeline_wait", "cache_refusals"],
            Preset::Nexus => &["sub_pieces", "pipeline_wait", "cache_refusals", "value_wait_narrow", "staging_idle", "settle_unlocked"],
            // (Speed, Speed + NEXUS, Speed+ and the profile build on the Recommended set, `BOOST`: on
            // 2026-12-03 they replaced it, and their runs lost the narrow value waits and the hang exit.)
            Preset::Speed => &[
                "value_wait_narrow",
                "pipeline_wait",
                "cache_refusals",
                "chroma_scrub",
                "hang_exit",
                "nested_split",
                "card_buffers_more",
                "narrow_barriers",
                "exact_runs",
                "fast_helpers",
            ],
            // Speed without `card_buffers_more` (its runs had new textures wait for video memory as
            // things loaded), with NEXUS's own entries.
            Preset::SpeedNexus => &[
                "value_wait_narrow",
                "pipeline_wait",
                "cache_refusals",
                "chroma_scrub",
                "hang_exit",
                "nested_split",
                "narrow_barriers",
                "exact_runs",
                "fast_helpers",
                "sub_pieces",
                "staging_idle",
                "settle_unlocked",
            ],
            Preset::SpeedPlus => &[
                "value_wait_narrow",
                "pipeline_wait",
                "cache_refusals",
                "chroma_scrub",
                "hang_exit",
                "nested_split",
                "card_buffers_more",
                "narrow_barriers",
                "exact_runs",
                "fast_helpers",
                "uav_defer",
                "pool_small",
            ],
            Preset::Profile => &["value_wait_narrow", "pipeline_wait", "cache_refusals", "chroma_scrub", "hang_exit", "gpu_profile"],
        }
    }
}

/// What the simple screen aims for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Goal {
    MaxFps,
    Balanced,
    Picture,
}

impl Goal {
    pub const ALL: [Goal; 3] = [Goal::MaxFps, Goal::Balanced, Goal::Picture];
    pub fn label(self) -> &'static str {
        match self {
            Goal::MaxFps => "Max FPS",
            Goal::Balanced => "Balanced",
            Goal::Picture => "Best picture",
        }
    }
    pub fn blurb(self) -> &'static str {
        match self {
            Goal::MaxFps => "Series S profile, lowest scene size. The most real frames.",
            Goal::Balanced => "Series X at 1440p with DLSS Balanced. The tested middle.",
            Goal::Picture => "Series X at 1440p, DLSS Quality. Sharper, slower.",
        }
    }
}

/// The memory fixes "Memory boost" turns on: the bottleneck-first set (hitches, copy-back,
/// waits). Not the ones known to flicker (texture levels on demand) or to cost a frame of
/// latency (two presents in the air).
/// What "boost" turns on. Not NEXUS-A (`sub_pieces`) until a run with its fix holds: its first
/// version hung the card in every run of 2026-12-01.
pub const BOOST: &[&str] = &["value_wait_narrow", "pipeline_wait", "cache_refusals", "chroma_scrub", "hang_exit"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The simple screen's choices; [`Settings::apply`] turns them into the rest.
    pub goal: Goal,
    pub boost: bool,
    pub framegen_on: bool,
    pub game_dir: String,
    /// `victory.exe`; empty: beside the launcher, else in the game folder.
    pub runtime: String,
    /// `VICTORY_HOME`; empty: `%LOCALAPPDATA%\victory`.
    pub home: String,
    pub cache_dir: String,
    pub console: Console,
    pub res: Res,
    pub s_height: String,
    pub dlss: String,
    /// 0: off; 2 to 6: frames shown per frame rendered.
    pub framegen: u32,
    pub fg_type: String,
    pub fps: u32,
    pub priority: Priority,
    pub preload: bool,
    pub preset: Preset,
    /// Experiments picked by hand (used with `Preset::Custom`).
    pub custom: Vec<String>,
    /// More `NAME=VALUE` lines.
    pub extra: String,
    /// Write the F1 menu's saved choices so the ones here take effect.
    pub override_menu: bool,
    /// Seconds of each run left out of its numbers (loading, shader warm-up).
    pub skip_seconds: u32,
    /// A free-form label for the next run ("downtown drive", "after driver update").
    pub run_label: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            goal: Goal::Balanced,
            boost: true,
            framegen_on: false,
            game_dir: String::new(),
            runtime: String::new(),
            home: String::new(),
            cache_dir: String::new(),
            console: Console::SeriesX,
            res: Res::Native1440,
            s_height: "720".into(),
            dlss: "quality".into(),
            framegen: 0,
            fg_type: "auto".into(),
            fps: 1000,
            priority: Priority::Normal,
            preload: false,
            preset: Preset::Shipped,
            custom: Vec::new(),
            extra: String::new(),
            override_menu: true,
            skip_seconds: 30,
            run_label: String::new(),
        }
    }
}

pub const GAME_EXE: &str = "game_scarlett_master.exe";

impl Settings {
    pub fn experiments_on(&self) -> Vec<&'static Experiment> {
        let ids: Vec<&str> = match self.preset {
            Preset::Custom => self.custom.iter().map(String::as_str).collect(),
            p => p.experiments().to_vec(),
        };
        EXPERIMENTS.iter().filter(|e| ids.contains(&e.id)).collect()
    }

    /// `NAME=VALUE` pairs from the experiments, then the extra lines (which win).
    pub fn switches(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut put = |k: &str, v: &str| {
            out.retain(|(n, _)| n != k);
            out.push((k.to_owned(), v.to_owned()));
        };
        // The runtime raises its process above normal unless told not to; the launcher's
        // Normal (its Recommended choice: a process above normal on every core froze the PC
        // while Windows took a hung card back) reached it as nothing until 2026-12-03.
        if self.priority == Priority::Normal {
            put("VICTORY_PROCESS_PRIORITY", "normal");
        }
        for e in self.experiments_on() {
            for (k, v) in e.switches {
                put(k, v);
            }
        }
        for line in self.extra.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim();
                if k.starts_with("VICTORY_") && k.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') {
                    put(k, v.trim());
                }
            }
        }
        out
    }

    /// Lines of the extra switches that are not `VICTORY_NAME=value`, to show as a warning.
    pub fn bad_extra_lines(&self) -> Vec<String> {
        self.extra
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter(|l| {
                !l.split_once('=').is_some_and(|(k, _)| {
                    let k = k.trim();
                    k.starts_with("VICTORY_") && k.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                })
            })
            .map(str::to_owned)
            .collect()
    }

    pub fn game_exe(&self) -> PathBuf {
        Path::new(&self.game_dir).join(GAME_EXE)
    }

    /// The arguments after `victory.exe`.
    pub fn args(&self) -> Vec<String> {
        let mut a = vec!["play".to_owned(), self.game_exe().to_string_lossy().into_owned()];
        if self.console == Console::SeriesS {
            a.push("--series-s".into());
        }
        a.extend(["--res".into(), self.res.arg().into()]);
        a.extend(["--dlss".into(), self.dlss.clone()]);
        if (2..=6).contains(&self.framegen) {
            a.extend(["--framegen".into(), self.framegen.to_string()]);
        }
        a.extend(["--fg-type".into(), self.fg_type.clone()]);
        a.extend(["--fps".into(), self.fps.clamp(1, 1000).to_string()]);
        if self.preload {
            a.push("--preload".into());
        }
        for (k, v) in self.switches() {
            a.push("--set".into());
            a.push(format!("{k}={v}"));
        }
        a
    }

    /// The F1 menu keys the launcher owns, as `victory play` reads them.
    pub fn menu_keys(&self) -> Vec<(&'static str, String)> {
        vec![
            ("VICTORY_MENU_CONSOLE", if self.console == Console::SeriesS { "series-s" } else { "series-x" }.to_owned()),
            ("VICTORY_MENU_RES", self.res.arg().to_owned()),
            ("VICTORY_MENU_S_RES", self.s_height.clone()),
            ("VICTORY_MENU_DLSS", self.dlss.clone()),
            ("VICTORY_MENU_FRAMEGEN", if (2..=6).contains(&self.framegen) { self.framegen.to_string() } else { "0".into() }),
            ("VICTORY_MENU_FG_TYPE", self.fg_type.clone()),
            ("VICTORY_MENU_FPS", self.fps.clamp(1, 1000).to_string()),
        ]
    }

    /// A short name of this configuration for the run history.
    pub fn summary(&self) -> String {
        let console = match self.console {
            Console::SeriesX => format!("X {}", self.res.arg()),
            Console::SeriesS => format!("S {}p", self.s_height),
        };
        let fg = if (2..=6).contains(&self.framegen) { format!(", FG {}x", self.framegen) } else { String::new() };
        let fps = if self.fps >= 1000 { "uncapped".to_owned() } else { format!("{} cap", self.fps) };
        format!("{console}, DLSS {}{fg}, {fps}", self.dlss)
    }

    /// Plain-language problems that would stop a start.
    pub fn problems(&self, runtime: Option<&Path>) -> Vec<String> {
        let mut p = Vec::new();
        if self.game_dir.trim().is_empty() {
            p.push("Choose the folder that holds your own dump of the title.".to_owned());
        } else if !self.game_exe().is_file() {
            p.push(format!("No {GAME_EXE} in the game folder."));
        }
        if runtime.is_none() {
            p.push("victory.exe not found: put it beside this launcher or in the game folder, or choose it.".to_owned());
        }
        p
    }
}

/// The experiments whose switches all appear in a run's `NAME=VALUE` list.
pub fn experiments_in(switches: &[String]) -> Vec<&'static Experiment> {
    EXPERIMENTS
        .iter()
        .filter(|e| e.switches.iter().all(|(k, v)| switches.iter().any(|s| s == &format!("{k}={v}"))))
        .collect()
}

/// The experiments, beyond the Recommended set ([`BOOST`]), that every one of `crashed` (the
/// switch lists of runs that crashed one after another) had on. None, with two runs or more that
/// had any, says an experiment is not the likely cause: on 2026-12-03 the GPU profile, Speed and
/// Speed+ all crashed at the same place, with nothing in common, from a bug of the build.
pub fn shared_beyond_recommended(crashed: &[&[String]]) -> Vec<&'static str> {
    let mut shared: Option<Vec<&'static str>> = None;
    for switches in crashed {
        let ids: Vec<&'static str> =
            experiments_in(switches).iter().map(|e| e.id).filter(|id| !BOOST.contains(id)).collect();
        shared = Some(match shared {
            None => ids,
            Some(s) => s.into_iter().filter(|id| ids.contains(id)).collect(),
        });
    }
    shared.unwrap_or_default()
}

/// After a crash with `crashed` on: the next set to try. First every high-risk one goes; then,
/// with none left, the later half of the rest (they are listed least risky first).
pub fn bisect_next(crashed: &[&'static Experiment]) -> Vec<&'static str> {
    let high = crashed.iter().any(|e| e.risk == Risk::High);
    let mut keep: Vec<&'static Experiment> = crashed.iter().copied().filter(|e| e.risk != Risk::High).collect();
    if !high {
        keep.sort_by_key(|e| match e.risk {
            Risk::Low | Risk::Diagnostic => 0,
            Risk::Medium => 1,
            Risk::High => 2,
        });
        keep.truncate(keep.len() / 2);
    }
    keep.iter().map(|e| e.id).collect()
}

impl Settings {
    /// The detailed settings for the simple choices on this hardware.
    pub fn apply(&mut self, hw: &crate::hardware::Hardware) {
        let dlss = hw.dlss();
        // Under 8 GB of video memory the Series X picture does not fit beside the copies.
        let small_card = hw.vram_mb > 0 && hw.vram_mb < 7 * 1024;
        match (self.goal, small_card) {
            // (Series S was taken off Max FPS for a day: every hung run was Series S, but NEXUS-A
            // was on in all of them too, and the hang was its shader's read past a buffer.)
            (Goal::MaxFps, _) | (_, true) => {
                self.console = Console::SeriesS;
                self.s_height = if dlss { "540" } else { "720" }.into();
                self.dlss = if dlss { "performance" } else { "off" }.into();
            }
            (Goal::Balanced, false) => {
                self.console = Console::SeriesX;
                self.res = if dlss { Res::Native1440 } else { Res::Up1080To1440 };
                self.dlss = if dlss { "balanced" } else { "off" }.into();
            }
            (Goal::Picture, false) => {
                self.console = Console::SeriesX;
                self.res = Res::Native1440;
                self.dlss = if dlss { "quality" } else { "off" }.into();
            }
        }
        // Frame generation needs DLSS upscaling on, on either kind (DLSS FG on RTX 40+, FSR 3 2x).
        self.framegen = if self.framegen_on && dlss { 2 } else { 0 };
        self.fg_type = "auto".into();
        self.fps = 1000;
        // Normal, not above: when the card hangs, Windows has to take it back (TDR) and redraw
        // the desktop; a game process above normal on every core made the PC freeze through it.
        self.priority = Priority::Normal;
        if self.boost {
            self.preset = Preset::Custom;
            let mut on: Vec<String> = BOOST.iter().map(|s| (*s).to_owned()).collect();
            if hw.ram_mb > 0 && hw.ram_mb < 31 * 1024 {
                on.push("staging_idle".into());
            }
            self.custom = on;
        } else {
            self.preset = Preset::Shipped;
            self.custom.clear();
        }
    }

    /// Whether the detailed settings are what [`Settings::apply`] makes of the simple ones.
    pub fn is_applied(&self, hw: &crate::hardware::Hardware) -> bool {
        let mut probe = self.clone();
        probe.apply(hw);
        probe == *self
    }

    /// Why the recommended settings are what they are, on this hardware.
    pub fn reasons(hw: &crate::hardware::Hardware) -> Vec<String> {
        let mut r = Vec::new();
        let gb = |mb: u64| mb as f64 / 1024.0;
        match hw.rtx() {
            Some(s) if s >= 40 => r.push(format!("RTX {s}: DLSS upscaling and DLSS frame generation.")),
            Some(s) => r.push(format!("RTX {s}: DLSS upscaling; frame generation is FSR 3 at 2x (DLSS FG needs RTX 40+).")),
            None if hw.vendor == crate::hardware::Vendor::Nvidia => r.push("No RTX: no DLSS, so no frame generation either.".into()),
            None => r.push("Not an NVIDIA RTX card: no DLSS, so no frame generation; this fork is tuned for NVIDIA.".into()),
        }
        if hw.vram_mb > 0 {
            let v = gb(hw.vram_mb);
            r.push(if hw.vram_mb >= 15 * 1024 {
                format!("{v:.0} GB video memory: room for the texture pool and the copies together.")
            } else if hw.vram_mb >= 7 * 1024 {
                format!("{v:.0} GB video memory: copies stay partly in PC memory, so copy-back is your bottleneck; NEXUS-A matters most here.")
            } else {
                format!("{v:.0} GB video memory: Series S profile, whatever the goal.")
            });
        }
        if hw.ram_mb > 0 {
            r.push(if hw.ram_mb < 31 * 1024 {
                format!("{:.0} GB RAM, under the 32 GB the fork asks for: texture staging is freed sooner.", gb(hw.ram_mb))
            } else {
                format!("{:.0} GB RAM: enough.", gb(hw.ram_mb))
            });
        }
        r.push("Frame rate uncapped and frame generation off: judge real frames first, then add frame generation.".into());
        r
    }
}

/// `victory-settings.txt` with the launcher's menu keys put in: every earlier line of those
/// keys is dropped (the last line of a key wins at a start, so leaving them would also work,
/// but the file would grow every start) and the new ones appended. Other lines stay as they
/// are, in order, with the file's own line ending.
pub fn merge_menu(text: &str, keys: &[(&str, String)]) -> String {
    let eol = if text.contains("\r\n") || text.is_empty() { "\r\n" } else { "\n" };
    let mut out = String::with_capacity(text.len() + 256);
    for line in text.lines() {
        let key = line.split_once('=').map(|(k, _)| k.trim());
        if key.is_some_and(|k| keys.iter().any(|(n, _)| *n == k)) {
            continue;
        }
        if line.trim() == LAUNCHER_MARK {
            continue;
        }
        out.push_str(line);
        out.push_str(eol);
    }
    out.push_str(LAUNCHER_MARK);
    out.push_str(eol);
    for (k, v) in keys {
        out.push_str(k);
        out.push('=');
        out.push_str(v);
        out.push_str(eol);
    }
    out
}

const LAUNCHER_MARK: &str = "# Set by the VIREON launcher";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_keys_replace_old_ones_and_keep_the_rest() {
        let text = "# Saved by the F1 menu\r\nVICTORY_MENU_DLSS=dlaa\r\nVICTORY_PAD_BUTTONS=x\r\nVICTORY_MENU_FPS=30\r\n";
        let s = Settings { dlss: "performance".into(), fps: 60, ..Settings::default() };
        let merged = merge_menu(text, &s.menu_keys());
        assert!(merged.contains("VICTORY_PAD_BUTTONS=x\r\n"));
        assert_eq!(merged.matches("VICTORY_MENU_DLSS=").count(), 1);
        assert!(merged.contains("VICTORY_MENU_DLSS=performance\r\n"));
        assert!(merged.contains("VICTORY_MENU_FPS=60\r\n"));
        // Merging twice changes nothing.
        assert_eq!(merge_menu(&merged, &s.menu_keys()), merged);
    }

    #[test]
    fn extra_lines_win_over_presets_and_bad_lines_are_dropped() {
        let s = Settings {
            preset: Preset::Steady,
            extra: "VICTORY_PIPELINE_WAIT_MS=33\n# note\nnot a switch\nvictory_lower=1\n".into(),
            ..Settings::default()
        };
        assert_eq!(
            s.switches(),
            vec![
                ("VICTORY_PROCESS_PRIORITY".to_owned(), "normal".to_owned()),
                ("VICTORY_CACHE_REFUSALS".to_owned(), "1".to_owned()),
                ("VICTORY_PIPELINE_WAIT_MS".to_owned(), "33".to_owned())
            ]
        );
        assert_eq!(s.bad_extra_lines(), vec!["not a switch".to_owned(), "victory_lower=1".to_owned()]);
    }

    #[test]
    fn args_name_every_choice() {
        let s = Settings {
            game_dir: "G".into(),
            console: Console::SeriesS,
            framegen: 2,
            fg_type: "fsr".into(),
            fps: 60,
            preset: Preset::Custom,
            custom: vec!["wc_bar".into()],
            ..Settings::default()
        };
        let a = s.args().join(" ");
        assert!(a.starts_with("play "));
        assert!(a.contains("--series-s"));
        assert!(a.contains("--framegen 2 --fg-type fsr --fps 60"));
        assert!(a.ends_with("--set VICTORY_WC_BAR=1"));
    }

    fn rig(name: &str, vram_gb: u64, ram_gb: u64) -> crate::hardware::Hardware {
        crate::hardware::Hardware {
            gpu: name.into(),
            vendor: crate::hardware::Vendor::Nvidia,
            vram_mb: vram_gb << 10,
            ram_mb: ram_gb << 10,
            threads: 16,
        }
    }

    #[test]
    fn recommendations_follow_the_card() {
        let rtx3080 = rig("NVIDIA GeForce RTX 3080", 10, 32);
        let mut s = Settings { goal: Goal::Balanced, framegen_on: true, ..Settings::default() };
        s.apply(&rtx3080);
        assert_eq!((s.console, s.res, s.dlss.as_str(), s.framegen), (Console::SeriesX, Res::Native1440, "balanced", 2));
        assert_eq!(s.preset, Preset::Custom);
        assert!(!s.custom.contains(&"sub_pieces".to_owned()) && !s.custom.contains(&"wc_bar".to_owned()));
        assert!(s.custom.contains(&"chroma_scrub".to_owned()));
        assert!(s.is_applied(&rtx3080));
        s.dlss = "dlaa".into();
        assert!(!s.is_applied(&rtx3080));

        let mut s = Settings { goal: Goal::MaxFps, ..Settings::default() };
        s.apply(&rtx3080);
        assert_eq!((s.console, s.s_height.as_str(), s.dlss.as_str()), (Console::SeriesS, "540", "performance"));
        assert_eq!(s.priority, Priority::Normal);
        assert!(s.is_applied(&rtx3080));

        let mut s = Settings { goal: Goal::MaxFps, ..Settings::default() };
        s.apply(&rig("NVIDIA GeForce GTX 1660", 6, 16));
        assert_eq!((s.console, s.s_height.as_str(), s.dlss.as_str(), s.framegen), (Console::SeriesS, "720", "off", 0));
        assert!(s.custom.contains(&"staging_idle".to_owned()));

        let mut s = Settings { goal: Goal::Picture, boost: false, ..Settings::default() };
        s.apply(&rig("NVIDIA GeForce RTX 5080", 16, 64));
        assert_eq!((s.dlss.as_str(), s.preset), ("quality", Preset::Shipped));
        assert!(s.experiments_on().is_empty());
        for id in BOOST {
            assert!(EXPERIMENTS.iter().any(|e| e.id == *id), "{id}");
        }
    }

    #[test]
    fn nexus_a_waits_for_a_run_that_holds() {
        let e = EXPERIMENTS.iter().find(|e| e.id == "sub_pieces").unwrap();
        assert_eq!(e.risk, Risk::High);
        assert!(!BOOST.contains(&"sub_pieces"));
        let t = EXPERIMENTS.iter().find(|e| e.id == "crash_trace").unwrap();
        assert_eq!((t.risk, t.switches), (Risk::Diagnostic, &[("VICTORY_D3D12_DRED", "light")][..]));
    }

    #[test]
    fn a_crash_bisects_high_risk_first_then_halves() {
        let crashed: Vec<String> = ["VICTORY_SUBMIT_FRAMES=2", "VICTORY_RESIDENT_LATER=1", "VICTORY_SUB_PIECES=1", "VICTORY_PIPELINE_WAIT_MS=50", "VICTORY_SETTLE_UNLOCKED=1", "VICTORY_CACHE_REFUSALS=1", "VICTORY_X=1"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let on = experiments_in(&crashed);
        assert_eq!(on.len(), 6);
        let next = bisect_next(&on);
        assert!(!next.contains(&"sub_pieces"));
        assert_eq!(next.len(), 5);
        // No high-risk left: half of the rest, the least risky kept.
        let second: Vec<&'static Experiment> = EXPERIMENTS.iter().filter(|e| next.contains(&e.id)).collect();
        let third = bisect_next(&second);
        assert_eq!(third.len(), 2);
        assert!(third.iter().all(|id| EXPERIMENTS.iter().any(|e| e.id == *id && e.risk == Risk::Low)));
    }

    /// Speed, Speed + NEXUS, Speed+ and the profile add to the Recommended set; they do not take
    /// it away (2026-12-03: their runs lost the narrow value waits and the hang exit).
    #[test]
    fn the_speed_presets_keep_the_recommended_set() {
        for p in [Preset::Speed, Preset::SpeedNexus, Preset::SpeedPlus, Preset::Profile] {
            for id in BOOST {
                assert!(p.experiments().contains(id), "{p:?} lacks {id}");
            }
        }
    }

    /// The launcher's Normal priority reaches the runtime, which otherwise raises itself.
    #[test]
    fn normal_priority_reaches_the_runtime() {
        let normal = Settings { priority: Priority::Normal, ..Settings::default() };
        assert!(normal.switches().iter().any(|(k, v)| k == "VICTORY_PROCESS_PRIORITY" && v == "normal"));
        let above = Settings { priority: Priority::AboveNormal, ..Settings::default() };
        assert!(!above.switches().iter().any(|(k, _)| k == "VICTORY_PROCESS_PRIORITY"));
    }

    #[test]
    fn crashes_with_nothing_in_common_point_away_from_the_experiments() {
        let switches = |p: Preset| -> Vec<String> {
            let s = Settings { preset: p, ..Settings::default() };
            s.switches().into_iter().map(|(k, v)| format!("{k}={v}")).collect()
        };
        let (profile, speed, plus) = (switches(Preset::Profile), switches(Preset::Speed), switches(Preset::SpeedPlus));
        // The three crashes of 2026-12-03: the profile and Speed share nothing beyond Recommended.
        assert!(shared_beyond_recommended(&[&profile, &speed, &plus]).is_empty());
        // Speed and Speed+ share Speed's own entries: those stay suspects.
        let both = shared_beyond_recommended(&[&speed, &plus]);
        assert!(both.contains(&"narrow_barriers") && !both.contains(&"uav_defer"), "{both:?}");
        assert!(shared_beyond_recommended(&[]).is_empty());
    }

    /// Speed + NEXUS is Speed less its bigger buffer allowance (new textures waited for video
    /// memory in Speed's run), plus NEXUS's own entries; the speed presets time nothing.
    #[test]
    fn speed_nexus_is_speed_without_the_buffer_allowance_and_with_nexus() {
        let both = Preset::SpeedNexus.experiments();
        assert!(!both.contains(&"card_buffers_more"));
        for id in Preset::Speed.experiments().iter().filter(|id| **id != "card_buffers_more") {
            assert!(both.contains(id), "lacks Speed's {id}");
        }
        for id in Preset::Nexus.experiments() {
            assert!(both.contains(id), "lacks NEXUS's {id}");
        }
        for p in [Preset::Speed, Preset::SpeedNexus, Preset::SpeedPlus] {
            for id in p.experiments() {
                let e = EXPERIMENTS.iter().find(|e| e.id == *id).expect("known");
                assert!(e.risk != Risk::Diagnostic, "{p:?} times the card with {id}");
            }
        }
    }

    #[test]
    fn every_preset_names_known_experiments() {
        for p in Preset::ALL {
            for id in p.experiments() {
                assert!(EXPERIMENTS.iter().any(|e| e.id == *id), "{id}");
            }
        }
    }
}
