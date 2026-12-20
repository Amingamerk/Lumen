# Tests the pure helpers of ram-run.ps1 (median, verdict, summary table, option handling, track choice).
# Run: pwsh -NoProfile -File scripts/ram-run.test.ps1
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

. (Join-Path $PSScriptRoot 'ram-run.ps1')

$script:failed = 0
$script:passed = 0

function Test-Case([string]$Name, [scriptblock]$Body) {
    try {
        & $Body
        $script:passed++
        Write-Host "ok   $Name"
    } catch {
        $script:failed++
        Write-Host "FAIL $Name"
        Write-Host "     $($_.Exception.Message)"
    }
}

function Assert-Equal($Expected, $Actual, [string]$What) {
    $e = @($Expected | ForEach-Object { [string]$_ }) -join ','
    $a = @($Actual | ForEach-Object { [string]$_ }) -join ','
    if ($e -cne $a) { throw "$What - expected '$e', got '$a'" }
}

function Assert-Throws([scriptblock]$Body, [string]$Pattern) {
    try { & $Body | Out-Null } catch {
        if ($_.Exception.Message -notmatch $Pattern) { throw "wrong error: $($_.Exception.Message)" }
        return
    }
    throw "expected an error matching '$Pattern'"
}

Test-Case 'median of an odd count is the middle value' {
    Assert-Equal 5 (Get-Median @(9, 1, 5)) 'median'
}
Test-Case 'median of an even count is the mean of the middle two' {
    Assert-Equal 3.5 (Get-Median @(4, 1, 3, 9)) 'median'
}
Test-Case 'median of one value is that value' {
    Assert-Equal 7.2 (Get-Median @(7.2)) 'median'
}
Test-Case 'median of nothing is an error' {
    Assert-Throws { Get-Median @() } 'no values'
}

Test-Case 'verdict passes at the budget and fails above it' {
    Assert-Equal pass (Get-Verdict 100 100) 'at budget'
    Assert-Equal fail (Get-Verdict 100.1 100) 'above budget'
}

Test-Case 'summary row holds median, headroom and verdict' {
    $row = New-SummaryRow -Scenario 'Idle' -Values @(95.1, 94.3, 97.0) -BudgetMB 100
    Assert-Equal 95.1 $row.Median 'median'
    Assert-Equal 4.9 $row.Headroom 'headroom'
    Assert-Equal pass $row.Verdict 'verdict'
}

Test-Case 'summary row without a budget has no verdict' {
    $row = New-SummaryRow -Scenario 'CPU' -Values @(0.2) -BudgetMB 0
    Assert-Equal 'n/a' $row.Verdict 'verdict'
}

Test-Case 'summary table is markdown with one cell per run' {
    $rows = @(
        New-SummaryRow -Scenario 'Idle' -Values @(95.1, 94.3, 97.0) -BudgetMB 100
        New-SummaryRow -Scenario 'Playing' -Values @(151, 140) -BudgetMB 150
    )
    $lines = @(Format-SummaryTable $rows -Runs 3)
    Assert-Equal '| Scenario | Run 1 | Run 2 | Run 3 | Median | Budget | Headroom | Verdict |' $lines[0] 'header'
    Assert-Equal '| Idle | 95.1 MB | 94.3 MB | 97.0 MB | 95.1 MB | 100 MB | 4.9 MB | pass |' $lines[2] 'idle row'
    Assert-Equal '| Playing | 151.0 MB | 140.0 MB | - | 145.5 MB | 150 MB | 4.5 MB | pass |' $lines[3] 'missing run'
}

Test-Case 'options default the exe and output below the repo root' {
    $root = Join-Path ([IO.Path]::GetTempPath()) ("ramrun-" + [guid]::NewGuid().ToString('N'))
    $exe = Join-Path $root 'src-tauri/target/release/lumen.exe'
    New-Item -ItemType Directory -Force (Split-Path $exe) | Out-Null
    Set-Content $exe ''
    try {
        $o = Resolve-RamRunOptions -RepoRoot $root -Runs 2
        Assert-Equal $exe $o.ExePath 'exe'
        if (-not $o.OutDir.StartsWith((Join-Path $root 'src-tauri/target/ram-run'))) { throw "out dir $($o.OutDir)" }
        Assert-Equal 2 $o.Runs 'runs'
    } finally { Remove-Item -LiteralPath $root -Recurse -Force }
}

Test-Case 'options reject a missing exe' {
    Assert-Throws { Resolve-RamRunOptions -RepoRoot ([IO.Path]::GetTempPath()) -ExePath 'nope/lumen.exe' } 'pnpm tauri build'
}

Test-Case 'options reject a run count outside 1 to 3' {
    Assert-Throws { Resolve-RamRunOptions -RepoRoot ([IO.Path]::GetTempPath()) -Runs 4 } 'Runs'
    Assert-Throws { Resolve-RamRunOptions -RepoRoot ([IO.Path]::GetTempPath()) -Runs 0 } 'Runs'
}

Test-Case 'track choice prefers a long mix and varies by run' {
    $names = @('Play Song A by X', 'Play 1 hour lofi by Y', 'Play Song B by X', 'Play 2 hours rain by Z')
    Assert-Equal 'Play 1 hour lofi by Y' (Select-Track $names -Run 1) 'run 1'
    Assert-Equal 'Play 2 hours rain by Z' (Select-Track $names -Run 2) 'run 2'
    Assert-Equal 'Play 1 hour lofi by Y' (Select-Track $names -Run 3) 'run 3 wraps'
}

Test-Case 'track choice falls back to the first ordinary song' {
    Assert-Equal 'Play Song A by X' (Select-Track @('Play Song A by X', 'Play Song B by X') -Run 1) 'fallback'
}

Test-Case 'track choice with no results is an error' {
    Assert-Throws { Select-Track @() -Run 1 } 'no results'
}

Test-Case 'the Spotify phase has the higher cap only while the window is open' {
    Assert-Equal 550 (Get-SpotifyBudget 'Spotify: playing, 5,000-row playlist open') 'playing'
    Assert-Equal 550 (Get-SpotifyBudget 'Spotify: start, sampled peak') 'start'
    Assert-Equal 200 (Get-SpotifyBudget 'Spotify: after the window closed') 'after'
}

Test-Case 'the Spotify rows get their own verdicts' {
    $collected = [ordered]@{ 'Spotify: playing, 5,000-row playlist open' = @(500.0); 'Spotify: after the window closed' = @(201.0) }
    $rows = @(New-SpotifyRows $collected)
    Assert-Equal @('pass', 'fail') @($rows.Verdict) 'verdicts'
}

Test-Case 'the app starts on the secondary screen and the caller variable comes back' {
    . (Join-Path $PSScriptRoot 'ram-run-ui.ps1')
    $seen = @{}
    function Get-Process { }
    function Get-Hwnd { [IntPtr]1 }
    function Start-Process { $seen.screen = $env:LUMEN_TEST_SCREEN; [pscustomobject]@{ Id = 1 } }
    $before = $env:LUMEN_TEST_SCREEN
    try {
        $env:LUMEN_TEST_SCREEN = $null
        $null = Start-App 'x'
        Assert-Equal 'secondary' $seen.screen 'default'
        Assert-Equal False (Test-Path Env:LUMEN_TEST_SCREEN) 'removed again'
        $env:LUMEN_TEST_SCREEN = 'off'
        $null = Start-App 'x' @('--list')
        Assert-Equal 'off' $seen.screen 'caller value'
        Assert-Equal 'off' $env:LUMEN_TEST_SCREEN 'kept'
        function Start-Process { throw 'no exe' }
        $env:LUMEN_TEST_SCREEN = $null
        Assert-Throws { Start-App 'x' } 'no exe'
        Assert-Equal False (Test-Path Env:LUMEN_TEST_SCREEN) 'removed after a failure'
    } finally { $env:LUMEN_TEST_SCREEN = $before }
}

Test-Case 'every launch quits when its window closes, so Stop-App sees it exit' {
    . (Join-Path $PSScriptRoot 'ram-run-ui.ps1')
    $seen = @{}
    function Get-Process { }
    function Get-Hwnd { [IntPtr]1 }
    function Start-Process { param($FilePath, $ArgumentList, [switch]$PassThru) $seen.args = @($ArgumentList); [pscustomobject]@{ Id = 1 } }
    $null = Start-App 'x'
    Assert-Equal '--quit-on-close' ($seen.args -join ' ') 'no arguments'
    $null = Start-App 'x' @('--list', '--keep-list')
    Assert-Equal '--list --keep-list --quit-on-close' ($seen.args -join ' ') 'with arguments'
}

function New-MockVolumeRange([double]$Initial) {
    $r = [pscustomobject]@{
        Current = [pscustomobject]@{ Value = $Initial }
        Calls   = [System.Collections.ArrayList]::new()
    }
    $r | Add-Member -MemberType ScriptMethod -Name SetValue -Value {
        param([double]$v)
        [void]$this.Calls.Add($v)
        $this.Current.Value = $v
    }
    $r
}

Test-Case 'muted run sets volume to 0 during the action and restores it after' {
    $range = New-MockVolumeRange 75
    function Get-Slider($App, [string]$Pattern) {
        Assert-Equal '^Volume$' $Pattern 'slider pattern'
        [pscustomobject]@{ Name = 'Volume' }
    }
    function Get-Range($Element) { $range }

    $seen = @{}
    $result = Invoke-WithMutedVolume ([pscustomobject]@{ Id = 1 }) {
        $seen.during = $range.Current.Value
        'done'
    } -SettleMs 0

    Assert-Equal 0 $seen.during 'volume during action'
    Assert-Equal 75 $range.Current.Value 'volume after action'
    Assert-Equal @(0, 75) @($range.Calls) 'SetValue sequence'
    Assert-Equal 'done' $result 'action result'
}

Test-Case 'muted run restores volume even when the action throws' {
    $range = New-MockVolumeRange 60
    function Get-Slider($App, [string]$Pattern) { [pscustomobject]@{ Name = 'Volume' } }
    function Get-Range($Element) { $range }

    Assert-Throws {
        Invoke-WithMutedVolume ([pscustomobject]@{ Id = 1 }) { throw 'playback failed' } -SettleMs 0
    } 'playback failed'

    Assert-Equal 60 $range.Current.Value 'restored volume'
    Assert-Equal @(0, 60) @($range.Calls) 'SetValue sequence'
}

Test-Case 'muted run leaves the slider alone when volume is already 0' {
    $range = New-MockVolumeRange 0
    function Get-Slider($App, [string]$Pattern) { [pscustomobject]@{ Name = 'Volume' } }
    function Get-Range($Element) { $range }

    $result = Invoke-WithMutedVolume ([pscustomobject]@{ Id = 1 }) { 'ok' } -SettleMs 0

    Assert-Equal 0 $range.Calls.Count 'SetValue call count'
    Assert-Equal 0 $range.Current.Value 'volume stays 0'
    Assert-Equal 'ok' $result 'action result'
}

Test-Case 'muted run warns instead of masking the action error when restore fails' {
    $range = New-MockVolumeRange 50
    $lookups = [ref]0
    function Get-Slider($App, [string]$Pattern) {
        $lookups.Value++
        if ($lookups.Value -gt 1) { throw 'window already closed' }
        [pscustomobject]@{ Name = 'Volume' }
    }
    function Get-Range($Element) { $range }

    $warnings = [System.Collections.ArrayList]::new()
    function Write-Warning([string]$Message) { [void]$warnings.Add($Message) }

    Assert-Throws {
        Invoke-WithMutedVolume ([pscustomobject]@{ Id = 1 }) { throw 'play failed' } -SettleMs 0
    } 'play failed'

    Assert-Equal @(0) @($range.Calls) 'muted before error'
    Assert-Equal 1 $warnings.Count 'warning emitted'
    if ($warnings[0] -notmatch 'window already closed') { throw "unexpected warning: $($warnings[0])" }
}

Write-Host "$script:passed passed, $script:failed failed"
if ($script:failed -gt 0) { exit 1 }
exit 0
