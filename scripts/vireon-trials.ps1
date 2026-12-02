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

.EXAMPLE
.\scripts\vireon-trials.ps1 -Game "D:\dump\game_scarlett_master.exe" -Trials 3 -WarmUp
#>
param(
    [Parameter(Mandatory = $true)][string]$Game,
    [string]$Victory = (Join-Path $PSScriptRoot "..\dist\VIREON\victory.exe"),
    [int]$Trials = 3,
    [string]$Res = "1080to1440",
    [string]$Dlss = "performance",
    [switch]$SeriesS,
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

$home_ = if ($env:VICTORY_HOME) { $env:VICTORY_HOME } else { Join-Path $env:LOCALAPPDATA "victory" }
$menuFile = Join-Path $home_ "victory-settings.txt"
$wanted = [ordered]@{
    "VICTORY_MENU_CONSOLE" = $(if ($SeriesS) { "series-s" } else { "series-x" });
    "VICTORY_MENU_RES" = $Res;
    "VICTORY_MENU_DLSS" = $Dlss;
    "VICTORY_MENU_FRAMEGEN" = "0";
    "VICTORY_MENU_FPS" = "1000"
}
if (Test-Path $menuFile) {
    $lines = Get-Content $menuFile
    $saved = @{}
    foreach ($l in $lines) { if ($l -match '^(VICTORY_MENU_[A-Z_]+)=(.*)$') { $saved[$matches[1]] = $matches[2].Trim() } }
    $differ = @($wanted.Keys | Where-Object { $saved.ContainsKey($_) -and $saved[$_] -ne $wanted[$_] })
    if ($differ.Count -gt 0) {
        if (-not $WriteMenu) {
            throw "the F1 menu saved other choices ($($differ -join ', ')) that override the options: rerun with -WriteMenu, or change them in F1"
        }
        $kept = @($lines | Where-Object { -not ($_ -match '^(VICTORY_MENU_[A-Z_]+)=' -and $wanted.Contains($matches[1])) })
        $kept += @($wanted.Keys | ForEach-Object { "$_=$($wanted[$_])" })
        Copy-Item $menuFile "$menuFile.before-trials" -Force
        Set-Content -Path $menuFile -Value $kept
        Write-Host "F1 menu choices set for the trials (the old file is $menuFile.before-trials)"
    }
}

$set = Join-Path $Out (Get-Date -Format "yyyyMMdd-HHmmss")
New-Item -ItemType Directory -Force -Path $set | Out-Null
$head = (& git -C (Join-Path $PSScriptRoot "..") rev-parse HEAD 2>$null)
# `control_variant` and `order` are what the summary reads: which variant is the control,
# whatever the names sort as.
@{ commit = $head; game_dir = (Split-Path $Game); res = $Res; dlss = $Dlss; series_s = [bool]$SeriesS;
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
