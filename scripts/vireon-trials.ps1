<#
.SYNOPSIS
Interleaved, matched trials of VIREON variants: the same save, route, resolution, DLSS mode
and cache state, frame generation off, each variant in a fresh process, in A B C A B C ... order.

.DESCRIPTION
For every trial the script starts `victory.exe play` directly (not through the launcher) with
the variant's switches and two capture files of its own, passed with --set (`victory play`
clears every other VICTORY_* variable of its environment):

  VICTORY_BENCH_CSV   every present: frame, elapsed_ms, frame_ms, draws, title_frame
  VICTORY_GPU_CSV     every timed GPU list: frame, kind, queue, gpu_us, complete

You play the route and quit the game; the script then starts the next trial. Mark the route by
playing it the same way every time (load the save, wait for the world, then the route); the
summary takes the gameplay stretch (from the first two seconds of 500+ draw frames to the last
such frame) and counts every frame inside it, low-draw ones included.

Before the first trial of a set, run one unmeasured warm-up start (-WarmUp) after any change of
the translator, so every variant starts with the same shader and pipeline caches.

At the end the script runs `vireon.exe --summary <folder>` (beside victory.exe), which writes
<folder>\summary.md: every trial, the median of each variant, and the CPU saving against the
first variant pair by pair.

What the runtime ran with is in each log's "effective rendering setup" line (console, picture
sizes, upscaler with the scene's and output's sizes, frame cap, frame generation, ray tracing,
stand-ins); the summary lists the setups and compares no pair whose setups differ. The F1 menu's
saved choices override the launch options (on the Series S profile VICTORY_MENU_S_RES picks the
DLSS mode), so the script pins them (-WriteMenu writes them; without it, it stops if they differ).

-Route names the route (warm: a stretch of gameplay already streamed in; streaming: a drive or
flight that streams the world): one set per route. -Reference makes a graphics reference set: the
title's own upscaling (DLSS off), every stand-in off and no pass left out, one trial per variant.

.EXAMPLE
.\scripts\vireon-trials.ps1 -Game "D:\dump\game_scarlett_master.exe" -Trials 3 -WarmUp -WriteMenu -SeriesS -Route warm

.EXAMPLE
.\scripts\vireon-trials.ps1 -Game "D:\dump\game_scarlett_master.exe" -Trials 1 -WriteMenu -SeriesS -Reference -Route warm
#>
param(
    [Parameter(Mandatory = $true)][string]$Game,
    [string]$Victory = (Join-Path $PSScriptRoot "..\dist\VIREON\victory.exe"),
    [int]$Trials = 3,
    [string]$Res = "1080to1440",
    [string]$Dlss = "performance",
    [switch]$SeriesS,
    # Series S picture (VICTORY_MENU_S_RES): 720, 626, 540 or 360; by default the DLSS mode's
    # (quality 720, balanced 626, performance 540, ultra performance 360; DLSS off: 720).
    [string]$SRes = "",
    # The route: warm or streaming (named in set.json and the folder).
    [ValidateSet("warm", "streaming")][string]$Route = "warm",
    # A graphics reference: the title's own upscaling, stand-ins off, nothing left out.
    [switch]$Reference,
    [string]$Out = (Join-Path $env:LOCALAPPDATA "vireon\trials"),
    # Variants by name: the switches each sets on top of the control. The first is the
    # control: the summary compares every other with it (set.json's control_variant). The
    # default: the control (NEXUS-A off), exact refresh runs asked the old way (their write-watch
    # asking still by envelopes, VICTORY_EXACT_ASK=0), exact runs end to end, and the repaired
    # NEXUS-A sub-page shader as a variant of its own.
    $Variants = $null,
    [switch]$WarmUp,
    # Write the F1 menu's saved choices (resolution, DLSS, frame generation off, uncapped) so
    # they match the options above; without it the script stops if they differ.
    [switch]$WriteMenu
)
$ErrorActionPreference = "Stop"
if ($null -eq $Variants) {
    $Variants = [ordered]@{
        "control"        = @();
        "exact-envelope" = @("VICTORY_EXACT_RUNS=1", "VICTORY_EXACT_ASK=0");
        "exact"          = @("VICTORY_EXACT_RUNS=1");
        "nexus-a"        = @("VICTORY_SUB_PIECES=1");
    }
}
$names = @($Variants.Keys)

if (-not (Test-Path $Victory)) { throw "victory.exe not found at $Victory (build with .\build.sh, or pass -Victory)" }
if (-not (Test-Path $Game)) { throw "no game executable at $Game" }
$Victory = (Resolve-Path $Victory).Path

# The control: one present in flight, texture levels on demand off, resident-later off, frame
# generation off. Said explicitly so a saved F1 choice or an old switch cannot change it.
$control = @(
    "VICTORY_SUBMIT_FRAMES=1",
    "VICTORY_LEVELS_ON_DEMAND=0",
    "VICTORY_RESIDENT_LATER=0",
    "VICTORY_FRAMEGEN=0"
)

if ($Reference) { $Dlss = "off" }
if ($SRes -eq "") {
    $SRes = @{ "quality" = "720"; "balanced" = "626"; "performance" = "540"; "ultraperformance" = "360" }[$Dlss]
    if (-not $SRes) { $SRes = "720" }
}
$home_ = if ($env:VICTORY_HOME) { $env:VICTORY_HOME } else { Join-Path $env:LOCALAPPDATA "victory" }
$menuFile = Join-Path $home_ "victory-settings.txt"
$wanted = [ordered]@{
    "VICTORY_MENU_CONSOLE" = $(if ($SeriesS) { "series-s" } else { "series-x" });
    "VICTORY_MENU_RES" = $Res;
    "VICTORY_MENU_S_RES" = $SRes;
    "VICTORY_MENU_DLSS" = $Dlss;
    "VICTORY_MENU_FRAMEGEN" = "0";
    "VICTORY_MENU_FPS" = "1000"
}
if ($Reference) {
    # Empty: the menu's OFF, which removes the switch (`victory play` drops empty menu values).
    foreach ($k in @("VICTORY_AMBIENT", "VICTORY_AMBIENT_SPECULAR", "VICTORY_AMBIENT_AIR", "VICTORY_LEAVE_OUT")) { $wanted[$k] = "" }
    $wanted["VICTORY_SHADOW_LIFT"] = "0"
    $wanted["VICTORY_PROBE_NEUTRAL"] = "0"
}
$saved = @{}
$lines = @()
if (Test-Path $menuFile) {
    $lines = Get-Content $menuFile
    foreach ($l in $lines) { if ($l -match '^(VICTORY_[A-Z0-9_]+)=(.*)$') { $saved[$matches[1]] = $matches[2].Trim() } }
}
# What the menu applies to every start beside the options: ray tracing and the stand-ins.
$applied = [ordered]@{}
foreach ($k in @("VICTORY_BVH_BUILDER", "VICTORY_HW_RT", "VICTORY_AMBIENT", "VICTORY_AMBIENT_SPECULAR", "VICTORY_AMBIENT_AIR",
                 "VICTORY_SHADOW_LIFT", "VICTORY_PROBE_NEUTRAL", "VICTORY_WATER_LIGHT", "VICTORY_LEAVE_OUT", "VICTORY_EARLY_DEPTH")) {
    $applied[$k] = $(if ($wanted.Contains($k)) { $wanted[$k] } elseif ($saved.ContainsKey($k)) { $saved[$k] } else { "(default)" })
}
if ($lines.Count -gt 0 -or $Reference) {
    # A menu choice differs if saved otherwise; a switch the reference turns off must be in
    # the file (empty: the menu's OFF), as without it `victory play`'s default applies.
    $differ = @($wanted.Keys | Where-Object {
        if ($_ -like "VICTORY_MENU_*") { $saved.ContainsKey($_) -and $saved[$_] -ne $wanted[$_] }
        else { -not $saved.ContainsKey($_) -or $saved[$_] -ne $wanted[$_] }
    })
    if ($differ.Count -gt 0) {
        if (-not $WriteMenu) {
            throw "the F1 menu saved other choices ($($differ -join ', ')) that override the options: rerun with -WriteMenu, or change them in F1"
        }
        $kept = @($lines | Where-Object { -not ($_ -match '^(VICTORY_[A-Z0-9_]+)=' -and $wanted.Contains($matches[1])) })
        $kept += @($wanted.Keys | ForEach-Object { "$_=$($wanted[$_])" })
        if (Test-Path $menuFile) { Copy-Item $menuFile "$menuFile.before-trials" -Force }
        Set-Content -Path $menuFile -Value $kept
        Write-Host "F1 menu choices set for the trials (the old file is $menuFile.before-trials)"
    }
}

$set = Join-Path $Out ((Get-Date -Format "yyyyMMdd-HHmmss") + "-$Route" + $(if ($Reference) { "-reference" } else { "" }))
New-Item -ItemType Directory -Force -Path $set | Out-Null
$head = (& git -C (Join-Path $PSScriptRoot "..") rev-parse HEAD 2>$null)
# `control_variant` and `order` are what the summary reads: which variant is the control,
# whatever the names sort as.
@{ commit = $head; game_dir = (Split-Path $Game); res = $Res; s_res = $SRes; dlss = $Dlss; series_s = [bool]$SeriesS;
   route = $Route; reference = [bool]$Reference; menu_applied = $applied;
   variants = $Variants; control = $control; trials = $Trials; control_variant = $names[0]; order = $names } |
   ConvertTo-Json -Depth 4 | Set-Content (Join-Path $set "set.json")

function Start-Trial([string]$name, [string[]]$switches, [string]$tag) {
    $csv = Join-Path $set "$tag.csv"
    $gpu = Join-Path $set "$tag-gpu.csv"
    $args_ = @("play", $Game, "--res", $Res, "--dlss", $Dlss, "--fps", "1000")
    if ($SeriesS) { $args_ += "--series-s" }
    foreach ($s in ($control + $switches)) { $args_ += @("--set", $s) }
    $args_ += @("--set", "VICTORY_BENCH_CSV=$csv", "--set", "VICTORY_GPU_CSV=$gpu")
    Write-Host ""
    Write-Host "=== $tag ($name): $($switches -join ' ')" -ForegroundColor Cyan
    Write-Host "    Load the save, play the route, quit the game."
    $started = Get-Date
    # (Start-Process joins the arguments with spaces: quote those that hold one.)
    $quoted = $args_ | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }
    $p = Start-Process -FilePath $Victory -ArgumentList $quoted -WorkingDirectory (Split-Path $Game) -PassThru -Wait
    $log = Get-ChildItem (Join-Path $home_ "logs") -Filter "victory-nvidia-play-*.log" -ErrorAction SilentlyContinue |
        Where-Object { $_.LastWriteTime -ge $started.AddSeconds(-5) } | Sort-Object LastWriteTime | Select-Object -Last 1
    if ($log) { Copy-Item $log.FullName (Join-Path $set "$tag.log") }
    $ok = (Test-Path $csv) -and ((Get-Item $csv).LastWriteTime -ge $started)
    @{ tag = $tag; variant = $name; switches = $switches; exit = $p.ExitCode; started = $started.ToString("o");
       csv_from_this_run = $ok } | ConvertTo-Json | Set-Content (Join-Path $set "$tag.json")
    if (-not $ok) { Write-Warning "$tag left no frame CSV of its own: it is not counted" }
}

if ($WarmUp) { Start-Trial "warm-up" $Variants[$names[0]] "warmup" }
# Counterbalanced: trial t starts at variant (t - 1), so none always runs first (A B C, B C A,
# C A B, ...): what a run leaves behind (file cache, shader cache, heat) falls on each in turn.
for ($t = 1; $t -le $Trials; $t++) {
    for ($k = 0; $k -lt $names.Count; $k++) {
        $name = $names[($k + $t - 1) % $names.Count]
        Start-Trial $name $Variants[$name] "$name-$t"
    }
}
Write-Host ""
# The summary: the launcher's own analysis (the same route rule as RESULTS).
$vireon = Join-Path (Split-Path $Victory) "vireon.exe"
if (Test-Path $vireon) {
    Start-Process -FilePath $vireon -ArgumentList @("--summary", "`"$set`"") -Wait -NoNewWindow
    Write-Host "Summary: $(Join-Path $set 'summary.md')"
} else {
    Write-Host "Trials in $set. Summary: vireon.exe --summary `"$set`""
}
