<#
.SYNOPSIS
Runs the end-of-milestone RAM check against the release lumen.exe and prints a summary table.

.DESCRIPTION
Launches the release app fresh -Runs times (default 3) and drives it over Windows UI Automation. Each
launch measures, in this order: idle, the 5,000-row playlist, one search and one resolve (sampled peak),
playing, a sampled steady peak, CPU share while minimized, and idle after the track ended. With -Login it
also does one launch per run that opens the login window (never signs in) and closes it again.
Memory is the summed private working set from scripts/measure-ram.ps1. The table has the 3-run medians.

Needs an interactive desktop: keep the window visible and untouched, at 100% display scaling. Searches
and resolves are paced: one resolve and at most two Enter presses for the one search per launch, 20 s between launches, no retry loops.
Close lumen.exe first; the script refuses to start while one is running.

After those launches comes the Spotify phase, one more launch per run, with a table of its own
(summary-spotify.md): a Spotify song playing in the web player (cap 550 MB while its window is open) and the app
after that window closed (cap 200 MB). It needs a playback account connected in a lumen.exe --list run and Node 24,
else it is skipped. Each of its launches starts one Spotify song (at most 3 per run), only within the checks' own cap
(spotify-check.ps1) and while the app's safety gate has not stopped playback, and sends no search, import or library
request.

.PARAMETER NoSpotify
Leave the Spotify phase out.

.PARAMETER Runs
Number of fresh launches, 1 to 3. Default 3.

.PARAMETER ExePath
Release exe. Default: src-tauri/target/release/lumen.exe under the repo root.

.PARAMETER OutDir
Where per-launch logs and summary.md / summary.json go. Default: src-tauri/target/ram-run/<timestamp>.

.PARAMETER Login
Also measure the login window (one extra launch per run).

.PARAMETER Query
Search text. Default 'lofi hip hop'.

.EXAMPLE
pwsh -File scripts/ram-run.ps1
#>
[CmdletBinding()]
param(
    [int]$Runs = 3,
    [string]$ExePath,
    [string]$OutDir,
    [switch]$Login,
    [switch]$NoSpotify,
    [string]$Query = 'lofi hip hop'
)

function Get-Median([double[]]$Values) {
    if (-not $Values -or $Values.Count -eq 0) { throw 'no values for a median' }
    $s = @($Values | Sort-Object)
    $n = $s.Count
    if ($n % 2 -eq 1) { return $s[($n - 1) / 2] }
    ($s[$n / 2 - 1] + $s[$n / 2]) / 2
}

function Get-Verdict([double]$Value, [double]$BudgetMB) {
    if ($BudgetMB -le 0) { return 'n/a' }
    if ($Value -le $BudgetMB) { 'pass' } else { 'fail' }
}

function New-SummaryRow([string]$Scenario, [double[]]$Values, [double]$BudgetMB, [string]$Unit = 'MB') {
    $median = [math]::Round((Get-Median $Values), 1)
    [pscustomobject]@{
        Scenario = $Scenario
        Values   = @($Values)
        Median   = $median
        Budget   = $BudgetMB
        Headroom = if ($BudgetMB -gt 0) { [math]::Round($BudgetMB - $median, 1) } else { $null }
        Verdict  = Get-Verdict $median $BudgetMB
        Unit     = $Unit
    }
}

function Format-SummaryTable([object[]]$Rows, [int]$Runs = 3) {
    $inv = [cultureinfo]::InvariantCulture
    $num = { param($v, $unit) [string]::Format($inv, '{0:0.0} {1}', $v, $unit) }
    $head = @('Scenario') + @(1..$Runs | ForEach-Object { "Run $_" }) + @('Median', 'Budget', 'Headroom', 'Verdict')
    '| ' + ($head -join ' | ') + ' |'
    '|' + (($head | ForEach-Object { '---' }) -join '|') + '|'
    foreach ($r in $Rows) {
        $cells = @($r.Scenario)
        foreach ($i in 0..($Runs - 1)) {
            $cells += if ($i -lt @($r.Values).Count) { & $num @($r.Values)[$i] $r.Unit } else { '-' }
        }
        $cells += & $num $r.Median $r.Unit
        $cells += if ($r.Budget -gt 0) { [string]::Format($inv, '{0:0.##} {1}', $r.Budget, $r.Unit) } else { '-' }
        $cells += if ($null -ne $r.Headroom) { & $num $r.Headroom $r.Unit } else { '-' }
        $cells += $r.Verdict
        '| ' + ($cells -join ' | ') + ' |'
    }
}

function Resolve-RamRunOptions([string]$RepoRoot, [int]$Runs = 3, [string]$ExePath, [string]$OutDir) {
    if ($Runs -lt 1 -or $Runs -gt 3) { throw "Runs must be 1 to 3, got $Runs" }
    if (-not $ExePath) { $ExePath = Join-Path $RepoRoot 'src-tauri/target/release/lumen.exe' }
    if (-not (Test-Path -LiteralPath $ExePath)) { throw "release exe not found: $ExePath. Build it with: pnpm tauri build --no-bundle" }
    if (-not $OutDir) { $OutDir = Join-Path $RepoRoot ('src-tauri/target/ram-run/' + (Get-Date -Format 'yyyyMMdd-HHmmss')) }
    [pscustomobject]@{ RepoRoot = $RepoRoot; Runs = $Runs; ExePath = (Resolve-Path -LiteralPath $ExePath).Path; OutDir = $OutDir }
}

# Picks the track to play from the "Play <title> by <artist>" button names: a long mix (so steady playback,
# the CPU reading and the seek fit inside it), varying by run; else the first ordinary song.
function Select-Track([string[]]$Names, [int]$Run) {
    $names = @($Names | Where-Object { $_ -match '^Play .+ by ' })
    if ($names.Count -eq 0) { throw 'no results to play' }
    $long = @($names | Where-Object { $_ -match '(?i)hour' })
    if ($long.Count) { return $long[($Run - 1) % $long.Count] }
    $short = @($names | Where-Object { $_ -notmatch '(?i)loop|mix|session' })
    if ($short.Count) { $short[0] } else { $names[0] }
}

# The Spotify phase's budgets: the higher cap holds only while the player window is open (ADR 0004).
function Get-SpotifyBudget([string]$Scenario) {
    if ($Scenario -like 'Spotify: after*') { 200 } else { 550 }
}

function New-SpotifyRows($Collected) {
    foreach ($k in $Collected.Keys) { New-SummaryRow $k $Collected[$k] (Get-SpotifyBudget $k) }
}

# Reads the Volume slider, sets it to 0 for -Action, and restores the previous value in finally
# so a launch never leaves the app muted (even when -Action throws). Expects Get-Slider and Get-Range in scope.
function Invoke-WithMutedVolume($App, [scriptblock]$Action, [int]$SettleMs = 300) {
    $range = Get-Range (Get-Slider $App '^Volume$')
    $saved = [double]$range.Current.Value
    if ($saved -eq 0) {
        return (& $Action)
    }
    $range.SetValue(0)
    try {
        & $Action
    } finally {
        try {
            (Get-Range (Get-Slider $App '^Volume$')).SetValue($saved)
            if ($SettleMs -gt 0) { Start-Sleep -Milliseconds $SettleMs }
        } catch {
            Write-Warning "could not restore volume: $($_.Exception.Message)"
        }
    }
}

if ($MyInvocation.InvocationName -eq '.') { return }

# ---- Driver (needs a desktop, UI Automation and the release build) ----
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$opts = Resolve-RamRunOptions -RepoRoot $repoRoot -Runs $Runs -ExePath $ExePath -OutDir $OutDir
. (Join-Path $PSScriptRoot 'ram-run-ui.ps1')
# Format-Sql and Invoke-Sql, then what the Spotify phase shares with the Milestone 9 checks.
. (Join-Path $PSScriptRoot 'milestone-check-m5.ps1')
. (Join-Path $PSScriptRoot 'spotify-check.ps1')
New-Item -ItemType Directory -Force $opts.OutDir | Out-Null

function Write-Log([string]$Dir, [string]$Message) {
    $line = "$(Get-Date -f HH:mm:ss) $Message"
    Add-Content (Join-Path $Dir 'log.txt') $line
    Write-Host $line
}

# One measured launch. Returns an ordered map of scenario -> value.
function Invoke-Launch([int]$Run, [string]$Dir) {
    function Log($m) { Write-Log $Dir $m }
    function Nav($pattern) { Invoke-Element (Find-Element $app $pattern 'Hyperlink') }
    function Position { (Get-Range (Get-Slider $app '^Seek$')).Current.Value }
    function Read-Sample($file) { Get-Content $file -Raw | ConvertFrom-Json }
    $m = [ordered]@{}
    # --list opens a throwaway library with the 5,000-song playlist, so the user's own library is never touched.
    $app = Start-App $opts.ExePath @('--list')
    try {
        Log "launched run $Run"
        Nav '^Home$'
        $m['Idle, home screen'] = (Measure-Once $app 30).TotalMB
        Nav '^The long haul'
        $m['5,000-row playlist open'] = (Measure-Once $app 30).TotalMB

        Invoke-WithMutedVolume $app {
            $found = Submit-Search $app $Query '^Play .+ by '
            if (-not $found) { throw 'search was not sent' }
            Start-Sleep 3
            $names = @(Find-All $app 'Button' | ForEach-Object { $_.Current.Name })
            $song = Select-Track $names -Run $Run
            Log "$(@($names | Where-Object { $_ -match '^Play .+ by ' }).Count) results, picked one"

            # One resolve per launch.
            $button = Find-Element $app "^$([regex]::Escape($song))$" 'Button'
            $sample = Join-Path $Dir 'resolve.sample.json'
            $sampler = Start-Sampler $app 35 $sample
            Start-Sleep 4
            $watch = [Diagnostics.Stopwatch]::StartNew()
            Invoke-Element $button
            Start-Sleep -Milliseconds 500
            $seen = $false
            while ($watch.Elapsed.TotalSeconds -lt 25) {
                if ((Position) -gt 0) { $seen = $true; break }
                Start-Sleep -Milliseconds 300
            }
            if (-not $seen) { throw 'the track did not start playing' }
            Log "playing after $([math]::Round($watch.Elapsed.TotalSeconds, 1)) s (includes UIA polling)"
            $sampler.WaitForExit()
            $m['Search + resolve, sampled peak'] = (Read-Sample $sample).PeakMB
            Start-Sleep 5

            Nav '^The long haul'
            $p0 = Position
            $m['Playing, 5,000-row playlist open'] = (Measure-Once $app 30).TotalMB
            $sample = Join-Path $Dir 'steady.sample.json'
            $sampler = Start-Sampler $app 30 $sample; $sampler.WaitForExit()
            $m['Playing, sampled peak over 30 s'] = (Read-Sample $sample).PeakMB
            if ((Position) -le $p0) { throw 'playback was not advancing' }

            [void][Win]::ShowWindow($app.Hwnd, 6); Start-Sleep 10
            try {
                if (-not [Win]::IsIconic($app.Hwnd)) { throw 'window is not minimized' }
                function CpuSeconds {
                    $all = @(Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, CreationDate, KernelModeTime, UserModeTime)
                    . $script:Measure
                    $sum = 0.0
                    foreach ($p in Get-ProcessTree -Processes $all -RootId $app.Id) { $sum += ($p.KernelModeTime + $p.UserModeTime) / 1e7 }
                    $sum
                }
                $a = CpuSeconds; $clock = [Diagnostics.Stopwatch]::StartNew(); Start-Sleep 60
                $b = CpuSeconds; $el = $clock.Elapsed.TotalSeconds
                $m['CPU while minimized and playing'] = [math]::Round(($b - $a) / $el / [Environment]::ProcessorCount * 100, 3)
            } finally {
                [void][Win]::ShowWindow($app.Hwnd, 9); Start-Sleep 3
            }

            # A short song may already have ended; the seek bar is then switched off.
            $slider = Get-Slider $app '^Seek$'
            if ($slider.Current.IsEnabled) {
                $seek = Get-Range $slider
                $max = $seek.Current.Maximum
                $seek.SetValue($max - ($max / 100))
            }
            $deadline = (Get-Date).AddSeconds(200)
            while ($true) {
                if (@(Find-All $app 'Button' | ForEach-Object { $_.Current.Name }) -ccontains 'Play') { break }
                if ((Get-Date) -gt $deadline) { throw 'the track did not end' }
                Start-Sleep 2
            }
            Nav '^Home$'
            $m['Idle after playback'] = (Measure-Once $app 30).TotalMB
        }
    } finally {
        Stop-App $app
        Log "closed; leftover processes: $(@(Get-Process lumen, yt-dlp*, deno* -ErrorAction SilentlyContinue).Count)"
    }
    $m
}

# Opens the login window and closes it again. Never signs in or disconnects.
function Invoke-LoginLaunch([int]$Run, [string]$Dir) {
    function Log($m) { Write-Log $Dir $m }
    $title = 'Sign in to YouTube Music'
    $app = Start-App $opts.ExePath
    try {
        Start-Sleep 30
        $button = Find-Element $app '^Sign in again$' 'Button'
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $sample = Join-Path $Dir 'login.sample.json'
        $sampler = Start-Sampler $app 170 $sample
        Start-Sleep 8
        $clicked = $watch.ElapsedMilliseconds
        Invoke-Element $button
        $deadline = (Get-Date).AddSeconds(15)
        while (-not ($h = Get-Hwnd $app.Id 'Tauri Window' $title)) { if ((Get-Date) -gt $deadline) { throw 'no login window' }; Start-Sleep -Milliseconds 200 }
        Start-Sleep 30
        $closed = $watch.ElapsedMilliseconds
        [void][Win]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
        Start-Sleep 2
        $sampler.WaitForExit()
        $s = Get-Content $sample -Raw | ConvertFrom-Json
        $base = ($s.Timeline | Select-Object -First 1).ProcessCount
        $up = $s.Timeline | Where-Object { $_.ProcessCount -gt $base } | Select-Object -First 1
        $closeAt = $closed + $(if ($up) { $up.ElapsedMs - $clicked } else { 0 })
        $after = @($s.Timeline | Where-Object { $_.ElapsedMs -ge $closeAt })
        $at60 = $after | Where-Object { $_.ElapsedMs -ge $closeAt + 60000 } | Select-Object -First 1
        Log "login window closed, peak $($s.PeakMB) MB"
        [ordered]@{
            'Login window open, peak'    = $s.PeakMB
            'Login window, 60 s after close' = $(if ($at60) { $at60.TotalMB } else { $after[-1].TotalMB })
        }
    } finally {
        Stop-App $app
        Log "closed; leftover processes: $(@(Get-Process lumen, yt-dlp*, deno* -ErrorAction SilentlyContinue).Count)"
    }
}

# One Spotify launch: a seeded song plays in the web player, then ends with nothing after it, so the window goes.
# -Gate is the safety gate's history so far; the one this launch leaves is returned with the figures.
function Invoke-SpotifyLaunch([int]$Run, [string]$Dir, [string]$Gate) {
    function Log($m) { Write-Log $Dir $m }
    function Nav($pattern) { Invoke-Element (Find-Element $app $pattern 'Hyperlink') }
    function Position { (Get-Range (Get-Slider $app '^Seek$')).Current.Value }
    function Assert-FromSpotify {
        if ((Select-Service @(Find-All $app 'Text' | ForEach-Object { $_.Current.Name })) -cne 'Spotify') { throw 'the song does not play from Spotify' }
        if (@(Get-SpotifyWindow $app).Count -ne 1) { throw 'there is no Spotify player window' }
    }
    $m = [ordered]@{}
    # The playlist's last song, so nothing follows it: one start, and its end closes the window.
    $song = @(Get-SpotifySongs)[-1]
    # Once for the fresh throwaway library, which is then filled.
    $app = Start-App $opts.ExePath @('--list')
    Start-Sleep 5
    Stop-App $app
    $sql = @(New-SpotifySeedSql $null '') + @(New-GateRestoreSql $Gate)
    Invoke-Sql ($sql -join "`n") exec
    Wait-GateTurn $Gate
    $app = Start-App $opts.ExePath @('--list', '--keep-list')
    try {
        Log "launched Spotify run $Run"
        Start-Sleep 10
        Invoke-WithMutedVolume $app {
            Nav "^$([regex]::Escape($script:SpotifyPlaylist)), playlist$"
            $button = Find-Element $app "^$([regex]::Escape("Play $($song.Title) by $($song.Artists)"))$" 'Button'
            $sample = Join-Path $Dir 'start.sample.json'
            $sampler = Start-Sampler $app 30 $sample
            Start-Sleep 4
            Invoke-Element $button
            $deadline = (Get-Date).AddSeconds(30)
            while ((Position) -le 0) {
                if ((Get-Date) -gt $deadline) { throw 'the Spotify song did not start playing' }
                Start-Sleep -Milliseconds 300
            }
            Assert-FromSpotify
            $sampler.WaitForExit()
            $m['Spotify: start, sampled peak'] = (Get-Content $sample -Raw | ConvertFrom-Json).PeakMB
            Nav '^The long haul'
            $p0 = Position
            $m['Spotify: playing, 5,000-row playlist open'] = (Measure-Once $app 30).TotalMB
            $sample = Join-Path $Dir 'steady.sample.json'
            $sampler = Start-Sampler $app 30 $sample; $sampler.WaitForExit()
            $m['Spotify: playing, sampled peak over 30 s'] = (Get-Content $sample -Raw | ConvertFrom-Json).PeakMB
            Assert-FromSpotify
            if ((Position) -le $p0) { throw 'playback was not advancing' }

            $seek = Get-Range (Get-Slider $app '^Seek$')
            $seek.SetValue($seek.Current.Maximum - 6000)
            # Long enough for the whole song, should the seek do nothing.
            $deadline = (Get-Date).AddSeconds(240)
            while (@(Get-SpotifyWindow $app).Count) {
                if ((Get-Date) -gt $deadline) { throw 'the Spotify player window did not close' }
                Start-Sleep 2
            }
            $m['Spotify: after the window closed'] = (Measure-Once $app 30).TotalMB
        }
        $after = Read-GateHistory
    } finally {
        Stop-App $app
        Log "closed; leftover processes: $(@(Get-Process lumen, yt-dlp*, deno* -ErrorAction SilentlyContinue).Count)"
    }
    [pscustomobject]@{ Metrics = $m; Gate = $after }
}

# Why the Spotify phase cannot run, or nothing.
function Get-SpotifyPhaseSkip([string]$Gate) {
    if (-not (Get-PlaybackConnected)) { return $script:NotConnected }
    if ((Get-GateWait $Gate (Get-UnixNow)) -lt 0) { return "the app's safety gate has stopped Spotify playback" }
    ''
}

# Read now: the launches below each replace the throwaway library that holds it.
$gate = ''
$spotifySkip = if ($NoSpotify) { 'left out with -NoSpotify' } else { '' }
if (-not $spotifySkip) {
    try {
        Restore-PlaybackProfile
        $gate = Read-GateHistory
        $spotifySkip = Get-SpotifyPhaseSkip $gate
    } catch { $spotifySkip = $_.Exception.Message }
}

$budgets = @{
    'Idle, home screen' = 200; '5,000-row playlist open' = 200; 'Search + resolve, sampled peak' = 0
    'Playing, 5,000-row playlist open' = 200; 'Playing, sampled peak over 30 s' = 200
    'Idle after playback' = 200; 'Login window open, peak' = 0; 'Login window, 60 s after close' = 200
}
$collected = [ordered]@{}
function Add-Metrics($metrics) { foreach ($k in $metrics.Keys) { if (-not $collected.Contains($k)) { $collected[$k] = @() }; $collected[$k] += [double]$metrics[$k] } }

$failedRun = 0
foreach ($run in 1..$opts.Runs) {
    $dir = Join-Path $opts.OutDir "run$run"
    New-Item -ItemType Directory -Force $dir | Out-Null
    try {
        Add-Metrics (Invoke-Launch $run $dir)
        if ($Login) { Start-Sleep 20; Add-Metrics (Invoke-LoginLaunch $run (Join-Path $opts.OutDir "login$run")) }
    } catch {
        # Keep what the finished launches measured; a failed launch is not retried.
        Write-Warning "run $run failed: $($_.Exception.Message)"
        $failedRun = $run
        break
    }
    if ($run -lt $opts.Runs) { Start-Sleep 20 }
}

$rows = foreach ($k in $collected.Keys) {
    if ($k -like 'CPU*') { New-SummaryRow $k $collected[$k] 2 '%' }
    else { New-SummaryRow $k $collected[$k] $(if ($budgets.ContainsKey($k)) { $budgets[$k] } else { 0 }) }
}
$table = Format-SummaryTable @($rows) -Runs $opts.Runs
$table | Set-Content (Join-Path $opts.OutDir 'summary.md')
$rows | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $opts.OutDir 'summary.json')
$table
if ($failedRun) { Write-Warning "run $failedRun failed; the table has the earlier runs only" }

# The Spotify phase, reported apart from the figures above.
$spotify = [ordered]@{}
$spotifyFailed = $false
if (-not $spotifySkip) {
    foreach ($run in 1..$opts.Runs) {
        $dir = Join-Path $opts.OutDir "spotify$run"
        New-Item -ItemType Directory -Force $dir | Out-Null
        try {
            $result = Invoke-SpotifyLaunch $run $dir $gate
            $gate = $result.Gate
            foreach ($k in $result.Metrics.Keys) { if (-not $spotify.Contains($k)) { $spotify[$k] = @() }; $spotify[$k] += [double]$result.Metrics[$k] }
        } catch {
            # No second try: what stopped this one may be the account.
            if ($_.Exception.Message -like 'SKIP: *') { $spotifySkip = $_.Exception.Message.Substring(6) }
            else { Write-Warning "Spotify run $run failed: $($_.Exception.Message)"; $spotifyFailed = $true }
            break
        }
    }
}
$report = @(if ($spotify.Count) { Format-SummaryTable @(New-SpotifyRows $spotify) -Runs $opts.Runs })
if ($spotifySkip) { $report += "Spotify phase skipped: $spotifySkip" }
if ($spotifyFailed) { $report += 'Spotify phase failed; any table above has the earlier runs only' }
$report | Set-Content (Join-Path $opts.OutDir 'summary-spotify.md')
''
$report
Write-Host "Results in $($opts.OutDir)"
if ($failedRun -or $spotifyFailed) { exit 1 }
