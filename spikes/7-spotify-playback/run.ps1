<#
.SYNOPSIS
Spike #79: plays a short fixed list of Spotify tracks in a hidden window on the separate free account
and measures it.

.DESCRIPTION
With no options: builds the spike, opens a login window if there is no saved login (log in with the
SEPARATE FREE account, never the main one), then plays the list in a hidden window and writes the
numbers to results/. Sound plays out loud. A full run takes about 35 to 45 minutes, pauses included.
It stops at the first 429, captcha, licence refusal or rejected session.

.PARAMETER Check
Without an account: hidden window on the login page and one track page. Plays nothing.

.PARAMETER Fake
Dry run of the whole sequence against a bundled stand-in player. No account, no network.

.PARAMETER Tracks
How many tracks of tracks.txt to play (3 to 6).

.PARAMETER Visible
Shows the player window during the run, to compare with the hidden one. Do not click in it.

.PARAMETER ClearStop
Lifts a saved stop (not a running 429 cool-down). Read the results of that run first.

.PARAMETER AllowNoUpgradeButton
Play although no upgrade button shows. Only if the account in use is certainly the free one.

.PARAMETER Forget
Deletes the saved login and the spike's WebView2 profiles.

.EXAMPLE
pwsh -File spikes/7-spotify-playback/run.ps1
#>
[CmdletBinding()]
param(
    [switch]$Check,
    [switch]$Fake,
    [ValidateRange(3, 6)]
    [int]$Tracks = 6,
    [switch]$ClearStop,
    [switch]$Visible,
    [switch]$AllowNoUpgradeButton,
    [switch]$Forget
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$name = 'spotify-playback-spike'
$data = Join-Path $env:LOCALAPPDATA 'lumen-spike-79'
$results = Join-Path $PSScriptRoot 'results'
$measureScript = Join-Path $PSScriptRoot '..\..\scripts\measure-ram.ps1'
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot 'target' }
$exe = Join-Path $targetDir "release\$name.exe"

if (Get-Process -Name $name -ErrorAction SilentlyContinue) { throw "$name is already running. Close it first." }

Write-Host 'Building (the first build takes several minutes)...'
cargo build --release --quiet --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }

New-Item -ItemType Directory -Force $data, $results | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$kind = if ($Check) { 'check' } elseif ($Fake) { 'fake' } else { 'live' }
$report = Join-Path $results "$stamp-$kind.json"
$common = @('--data', $data, '--tracks', (Join-Path $PSScriptRoot 'tracks.txt'), '--count', "$Tracks", '--results', $report)
if ($Fake) { $common += '--fake' }

if ($Forget) {
    & $exe forget --data $data
    exit $LASTEXITCODE
}

if (-not $Check) {
    $statusArgs = @('status') + $common
    if ($ClearStop) { $statusArgs += '--clear-stop' }
    & $exe @statusArgs
    if ($LASTEXITCODE -eq 3) {
        & $exe login @common
        if ($LASTEXITCODE -ne 0) { throw 'Login did not finish.' }
        & $exe status @common
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Get-ChildItem $data -File | Where-Object { $_.Name -match '^(phase|ack)-' } | Remove-Item

$mode = if ($Check) { 'check' } else { 'run' }
$appArgs = @($mode) + $common
if ($AllowNoUpgradeButton) { $appArgs += '--allow-no-upgrade-button' }
if ($Visible) { $appArgs += '--visible' }

# Seconds to wait and then to sample, for each moment the app announces.
$plan = [ordered]@{
    'check-open'   = @(5, 20)
    'check-player' = @(5, 20)
    'playing'      = if ($Fake) { @(1, 10) } else { @(0, 60) }
    'closed'       = @(30, 20)
}
$ram = [ordered]@{}

$quoted = $appArgs | ForEach-Object { '"{0}"' -f $_ }
$app = Start-Process -FilePath $exe -ArgumentList $quoted -NoNewWindow -PassThru
$null = $app.Handle # keeps the exit code readable
try {
    while (-not $app.HasExited) {
        foreach ($moment in $plan.Keys) {
            if ($ram.Contains($moment) -or -not (Test-Path (Join-Path $data "phase-$moment"))) { continue }
            $wait, $sample = $plan[$moment]
            Write-Host "Measuring RAM: $moment ($sample s)..."
            $json = pwsh -NoProfile -File $measureScript -ProcessId $app.Id -WaitSeconds $wait -SampleSeconds $sample -AsJson
            if ($LASTEXITCODE -eq 0) {
                $summary = ($json -join "`n") | ConvertFrom-Json
                $totals = @($summary.Timeline.TotalMB | Sort-Object)
                $ram[$moment] = [ordered]@{
                    MedianMB  = $totals[[int][math]::Floor(($totals.Count - 1) / 2)]
                    PeakMB    = $summary.PeakMB
                    Samples   = $summary.SampleCount
                    Processes = @($summary.PeakProcesses | Select-Object Name, Role, PrivateWS_MB)
                }
                Write-Host "  median $($ram[$moment].MedianMB) MB, peak $($ram[$moment].PeakMB) MB, $($ram[$moment].Processes.Count) processes"
            } else {
                Write-Warning "RAM measurement '$moment' failed."
                $ram[$moment] = $null
            }
            New-Item -ItemType File -Force (Join-Path $data "ack-$moment") | Out-Null
        }
        Start-Sleep -Seconds 1
    }
} finally {
    if (-not $app.HasExited) { $app.Kill($true) }
}

$ramFile = Join-Path $results "$stamp-$kind-ram.json"
$ram | ConvertTo-Json -Depth 5 | Set-Content $ramFile
Write-Host ''
Write-Host "Exit code $($app.ExitCode). Results:"
if (Test-Path $report) { Write-Host "  $report" }
Write-Host "  $ramFile"
exit $app.ExitCode
