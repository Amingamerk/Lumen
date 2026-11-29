# Reads Lumen's Windows media session, or presses one of its buttons. Used by milestone-check.ps1.
# Runs in Windows PowerShell 5.1 (powershell.exe), which can call the WinRT API; PowerShell 7 cannot.
# Prints one line: the answer as base64 of UTF-8 JSON, so titles survive the console encoding.
param([ValidateSet('read', 'toggle', 'next', 'previous')][string]$Action = 'read')
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$Manager = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime]
$Properties = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties, Windows.Media.Control, ContentType = WindowsRuntime]
$asTask = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
} | Select-Object -First 1
function Wait-Operation($Operation, [type]$Type) {
    $task = $asTask.MakeGenericMethod($Type).Invoke($null, @($Operation))
    if (-not $task.Wait(10000)) { throw 'the media session call timed out' }
    $task.Result
}

$sessions = Wait-Operation ($Manager::RequestAsync()) $Manager
$all = @($sessions.GetSessions())
$current = $sessions.GetCurrentSession()
$lumen = $all | Where-Object { $_.SourceAppUserModelId -match 'lumen' } | Select-Object -First 1
$answer = [ordered]@{
    apps     = @($all | ForEach-Object { $_.SourceAppUserModelId })
    current  = if ($current) { $current.SourceAppUserModelId } else { '' }
    found    = [bool]$lumen
    accepted = $false
}
if ($lumen) {
    if ($Action -eq 'toggle') { $answer.accepted = Wait-Operation ($lumen.TryTogglePlayPauseAsync()) ([bool]) }
    elseif ($Action -eq 'next') { $answer.accepted = Wait-Operation ($lumen.TrySkipNextAsync()) ([bool]) }
    elseif ($Action -eq 'previous') { $answer.accepted = Wait-Operation ($lumen.TrySkipPreviousAsync()) ([bool]) }
    else {
        $song = Wait-Operation ($lumen.TryGetMediaPropertiesAsync()) $Properties
        $answer.title = $song.Title
        $answer.artist = $song.Artist
        $answer.status = [string]$lumen.GetPlaybackInfo().PlaybackStatus
    }
}
[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes((ConvertTo-Json $answer -Compress)))
