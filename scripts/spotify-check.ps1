# What the Milestone 9 checks (milestone-check-m9.ps1) and the Spotify phase of ram-run.ps1 share: the seeded songs,
# the playback account of --list runs, the app's safety gate, the checks' own cap and the hidden player window. Dot-sourced by both, after
# milestone-check-m5.ps1, whose Format-Sql and Invoke-Sql it uses.
#
# Nothing here reads a secret: the account is told from the Credential Manager target names and its profile folder.
# Nothing here asks Spotify anything: only the app does, when a song loads in its web player, and only while its safety
# gate has not stopped playback. The app limits no starts, so the checks cap themselves: they go by what the gate has
# counted, wait for their own turn and never edit those counts.

$script:SpotifyPlaylist = 'Spotify check'
$script:SpotifyWindowTitle = 'Lumen: Spotify player'
$script:PlaybackCredential = 'lumen-spotify-playback-list'
$script:PlaybackProfile = 'spotify-playback-profile-list'
$script:MaxSpotifyStarts = 3
# The checks' own cap on unattended runs. The window is the one the gate counts over
# (src-tauri/src/sources/spotify/web_player/gate.rs).
$script:GateWindowSeconds = 1800
$script:CheckMaxStarts = 7
$script:CheckMaxLicences = 8
$script:NotConnected = 'the Spotify playback account is not connected for --list runs: start lumen.exe --list, connect Spotify playback, close it and rerun'

# Public catalogue songs from the Milestone 9 playback spike (docs/spikes/7-spotify-playback.md). The web player plays a song only under the title
# the library holds, so these are the titles it shows for them (since December 2026 the first one with its remaster
# suffix): with another, the song plays in the window but never counts as started, and the app falls back to its match.
function Get-SpotifySongs {
    foreach ($song in @(
            @('4cOdK2wGLETKBW3PvgPWqT', 'Never Gonna Give You Up - 2022 Remaster', 'Rick Astley', 213573),
            @('3n3Ppam7vgaVa1iaRUc9Lp', 'Mr. Brightside', 'The Killers', 222973))) {
        [pscustomobject]@{ SpotifyId = $song[0]; Title = $song[1]; Artists = $song[2]; DurationMs = $song[3] }
    }
}

# A playlist of the two Spotify songs and, with -OtherId, that library song after them. The first Spotify song is
# matched to the YouTube video -Match (Id, Title, DurationMs) if one is given; every other one is marked as having no
# match with its SoundCloud search done, so nothing waits to be matched and no search is sent for them.
function New-SpotifySeedSql($Match, [string]$OtherId) {
    $playlist = '00000000-0000-4000-8000-0000000000fd'
    "INSERT INTO playlists (id, name) VALUES ('$playlist', $(Format-Sql $script:SpotifyPlaylist));"
    $n = 0
    foreach ($song in @(Get-SpotifySongs)) {
        $id = '00000000-0000-4000-8000-{0:d12}' -f (301 + $n)
        $artists = Format-Sql (ConvertTo-Json @($song.Artists) -Compress)
        "INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('$id', $(Format-Sql $song.Title), $artists, $($song.DurationMs));"
        "INSERT INTO track_sources (kind, source_id, track_id) VALUES ('spotify', '$($song.SpotifyId)', '$id');"
        "INSERT INTO playlist_entries (playlist_id, position, track_id) VALUES ('$playlist', $n, '$id');"
        if ($n -eq 0 -and $Match) {
            'INSERT INTO matches (from_kind, from_id, to_kind, to_id, artist_score, title_score, duration_score, overall_score,'
            '  to_title, to_artists, to_duration_ms)'
            "  VALUES ('spotify', '$($song.SpotifyId)', 'youtube', $(Format-Sql $Match.Id), 100, 100, 100, 100,"
            "  $(Format-Sql $Match.Title), $artists, $([int]$Match.DurationMs));"
        } else {
            "INSERT INTO spotify_unmatched (source_id, soundcloud_tried) VALUES ('$($song.SpotifyId)', 1);"
        }
        $n++
    }
    if ($OtherId) { "INSERT INTO playlist_entries (playlist_id, position, track_id) VALUES ('$playlist', $n, $(Format-Sql $OtherId));" }
}

# Puts the gate's saved history into a fresh library, so a new --list run does not forget the starts of the last one.
function New-GateRestoreSql([string]$History) {
    if (-not $History) { return }
    "INSERT OR REPLACE INTO spotify_gate (id, history) VALUES (1, $(Format-Sql $History));"
}

# Whether a --list run has a playback account: its credential's target name and its profile folder, as the app asks.
function Test-PlaybackAccount([string[]]$CmdkeyLines, [string]$ProfileDir) {
    $target = 'target=\S*\.' + [regex]::Escape($script:PlaybackCredential) + '\s*$'
    [bool](@($CmdkeyLines | Where-Object { $_ -match $target }).Count) -and (Test-Path -LiteralPath $ProfileDir -PathType Container)
}

function ConvertFrom-GateHistory([string]$History) {
    if (-not $History) { return }
    $History | ConvertFrom-Json
}

function Get-HistoryList($History, [string]$Name) {
    if ($History -and $History.PSObject.Properties[$Name]) { @($History.$Name | ForEach-Object { [long]$_ }) }
}

# How many seconds until the checks may make a start at the Unix time -Now, by their own cap; -1 while the app's
# gate has stopped playback. One second is added, as the gate counts in whole seconds.
function Get-GateWait([string]$History, [long]$Now) {
    $h = ConvertFrom-GateHistory $History
    if (-not $h) { return 0 }
    if ($h.PSObject.Properties['needs_login'] -and $h.needs_login) { return -1 }
    if ($h.PSObject.Properties['cooldown_until'] -and $h.cooldown_until -and [long]$h.cooldown_until -gt $Now) { return -1 }
    $until = $Now
    foreach ($limit in @(@('starts', $script:CheckMaxStarts), @('licences', $script:CheckMaxLicences))) {
        $recent = @(Get-HistoryList $h $limit[0] | Where-Object { $_ + $script:GateWindowSeconds -gt $Now } | Sort-Object)
        # Free again once enough of the oldest have left the window.
        if ($recent.Count -ge $limit[1]) { $until = [Math]::Max($until, $recent[$recent.Count - $limit[1]] + $script:GateWindowSeconds) }
    }
    if ($until -gt $Now) { [int]($until - $Now + 1) } else { 0 }
}

# What is wrong with the starts the gate counted from the Unix time -Since on, or nothing.
function Get-StartProblem([string]$History, [long]$Since) {
    $all = @(Get-HistoryList (ConvertFrom-GateHistory $History) 'starts' | Sort-Object)
    $new = @($all | Where-Object { $_ -ge $Since })
    if (-not $new.Count) { return 'the gate counted no start' }
    if ($new.Count -gt $script:MaxSpotifyStarts) { return "$($new.Count) starts, more than $($script:MaxSpotifyStarts)" }
    ''
}

# The player window's handles among [Win]::Top lines ('handle|class|visible|title'). It is hidden, so any visibility.
function Select-SpotifyWindows([string[]]$Windows) {
    foreach ($w in $Windows) {
        $handle, $class, $visible, $title = $w -split '\|', 4
        if ($title -ceq $script:SpotifyWindowTitle) { [pscustomobject]@{ Handle = $handle; Visible = $visible -eq 'True' } }
    }
}

# The service the player bar names, or nothing: from its text names ('From Spotify'), or, for a song with more than
# one source, from the names of its pressed buttons (the source pill 'Play from Spotify').
function Select-Service([string[]]$TextNames, [string[]]$PressedNames = @()) {
    foreach ($said in @(@('From', $TextNames), @('Play from', $PressedNames))) {
        foreach ($n in $said[1]) { if (($n -replace [char]0x00A0, ' ') -cmatch "^$($said[0]) (Spotify|YouTube Music|SoundCloud)$") { return $Matches[1] } }
    }
    ''
}

# ---- Driver ----
function Get-PlaybackProfileDir { Join-Path $env:LOCALAPPDATA "dev.lumen.player/$($script:PlaybackProfile)" }

# A check that renames the profile away puts it back; this does it for a run that ended in between.
function Restore-PlaybackProfile {
    $dir = Get-PlaybackProfileDir
    $aside = "$dir.check-aside"
    if (-not (Test-Path -LiteralPath $aside)) { return }
    if (Test-Path -LiteralPath $dir) { throw "both $dir and $aside exist: keep the signed-in one under the first name" }
    $deadline = (Get-Date).AddSeconds(20)
    while ($true) {
        try { Rename-Item -LiteralPath $aside -NewName (Split-Path -Leaf $dir); return }
        catch { if ((Get-Date) -gt $deadline) { throw "could not rename $aside back" }; Start-Sleep -Milliseconds 500 }
    }
}

function Get-PlaybackConnected {
    $lines = @(& cmdkey.exe /list)
    if ($LASTEXITCODE -ne 0) { throw 'cmdkey could not list the targets' }
    Test-PlaybackAccount $lines (Get-PlaybackProfileDir)
}

# The gate history of the throwaway library the last --list run left, as text; nothing without one.
function Read-GateHistory {
    if (-not (Test-Path -LiteralPath (Join-Path ([IO.Path]::GetTempPath()) 'lumen-list/library.db'))) { return '' }
    $rows = @(Invoke-Sql 'SELECT history FROM spotify_gate WHERE id = 1' query)
    if ($rows.Count -and $rows[0]) { [string]$rows[0].history } else { '' }
}

function Get-UnixNow { [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() }

# Waits until the checks may make a start. Throws 'SKIP: ...' while the app's gate has stopped playback or the turn is
# far off.
function Wait-GateTurn([string]$History, [int]$LongestSeconds = 300) {
    $wait = Get-GateWait $History (Get-UnixNow)
    if ($wait -lt 0) { throw "SKIP: the app's safety gate has stopped Spotify playback" }
    if ($wait -gt $LongestSeconds) { throw "SKIP: the checks' own Spotify cap allows the next start in $wait s only" }
    if ($wait) { Write-Host "waiting $wait s for the checks' own Spotify cap"; Start-Sleep $wait }
}

function Get-SpotifyWindow($App) { Select-SpotifyWindows @([Win]::Top($App.Id)) }
