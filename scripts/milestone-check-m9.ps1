# The Milestone 9 (Spotify playback in the web player) checks of milestone-check.ps1, which dot-sources this file,
# milestone-check-m5.ps1, milestone-check-m7.ps1 (shared helpers) and spotify-check.ps1.
#
# A --list run keeps its playback account apart from the user's, so it has to be connected once by hand in such a run
# (lumen.exe --list, connect Spotify playback, close). Without it every check that needs Spotify is skipped.
#
# The setup sends one YouTube Music search and fills the throwaway library with two public Spotify songs. No import,
# liked songs, playlist or other library is read from any service. At most 3 Spotify starts per run (the checks plan
# 2), each only within the checks' own cap (spotify-check.ps1) and while the app's safety gate has not stopped
# playback: the app limits no starts itself. YouTube Music streams: the first song's match and one search song.
# Playback is muted.
#
# Checks 2 to 4 test what #176 asks for: in a build without it a failure is reported as SKIP.

# Whether the commit messages -Log hold the change of #176: a line that closes it, or the subject of its squash
# commit (PR #193), which does not name the issue.
function Test-LogHas176([string]$Log) {
    $Log -match '(?im)^\s*(closes|fixes) #176\b' -or $Log -match '(?im)^feat: control a spotify song in the web player\b'
}

# The reason to report for a failed check of #176's behaviour.
function Get-176Failure([string]$Message, [bool]$Has176) {
    if ($Has176 -or $Message -like 'SKIP: *') { return $Message }
    "SKIP: this build lacks #176: $Message"
}

# Where check 3 seeks to: well ahead of where the song is, leaving time for a wait before its end.
function Get-SeekTarget([double]$PositionMs) { if ($PositionMs -lt 40000) { 60000 } else { $PositionMs + 30000 } }

# ---- Driver ----
function Get-PlayerService {
    $bar = Find-Named 'Player' 'Group'
    if (-not $bar) { return '' }
    $all = @(Get-Descendants $bar)
    $texts = @($all | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Text } | ForEach-Object { $_.Current.Name })
    $pressed = @($all | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button } |
            Where-Object { $t = Get-Pattern $_ 'Toggle'; $t -and [string]$t.Current.ToggleState -ceq 'On' } | ForEach-Object { $_.Current.Name })
    Select-Service $texts $pressed
}

# The row plays and the player bar names -Service.
function Wait-From([int]$Row, [string]$Service) {
    $took = Wait-Playing $Row
    try { $null = Wait-Until { (Get-PlayerService) -ceq $Service } 5 'service' }
    catch { throw "row $Row does not play from $Service but from '$(Get-PlayerService)'" }
    $took
}

# Spends one of the run's Spotify starts and waits for the checks' own cap. Called before every press that loads a
# song in the web player.
function Use-SpotifyStart {
    if ($script:spotifyStarts -ge $script:MaxSpotifyStarts) { throw "SKIP: the run's $($script:MaxSpotifyStarts) Spotify starts are used up" }
    Wait-GateTurn (Read-GateHistory)
    $script:spotifyStarts++
    Log "Spotify start $($script:spotifyStarts) of at most $($script:MaxSpotifyStarts)"
}

function Open-SpotifyPlaylist {
    Press-Named "$($script:SpotifyPlaylist), playlist" 'Hyperlink'
    $null = Get-Named "Remove $(Title 1) from this playlist" 'Button'
}

# Row 1 plays in the web player. Starts it only if it is not there already, from its Spotify badge: it has a match,
# which plays from anywhere else on the row.
function Confirm-FirstSong {
    if ($script:spotifyHalt) { throw "SKIP: not run: $($script:spotifyHalt)" }
    $v = Get-Player
    if ($v -and $v.Title -ceq (Title 1) -and (Get-PlayerService) -ceq 'Spotify') {
        if ($v.Button -ceq 'Play') { Press-Player 'Play' }
        return Wait-From 1 'Spotify'
    }
    Open-SpotifyPlaylist
    Use-SpotifyStart
    try {
        Press-Named "Play $(Title 1) on Spotify"
        Assert-Current 1
        Wait-From 1 'Spotify'
    } catch {
        # Never a second try: what stopped this one may be the account.
        $script:spotifyHalt = 'the first Spotify song did not play in the web player'
        throw
    }
}

# Row 2 plays in the web player, reached by Next from row 1.
function Confirm-SecondSong {
    $v = Get-Player
    if ($v -and $v.Title -ceq (Title 2) -and (Get-PlayerService) -ceq 'Spotify') { return }
    $null = Confirm-FirstSong
    Use-SpotifyStart
    $v = Get-Player
    if ($v.Title -cne (Title 1)) { $script:spotifyHalt = 'row 1 ended while waiting for the next start'; throw $script:spotifyHalt }
    try {
        Press-Player 'Next'
        $null = Wait-From 2 'Spotify'
    } catch {
        $script:spotifyHalt = 'the second Spotify song did not play in the web player'
        throw
    }
}

# A check that needs Spotify; with -Needs176 a failure in a build without it is a skip. The check is handed over as
# an argument: Invoke-Check's own $Body would hide this function's, and the wrapper would run itself until the call
# depth overflowed.
function Invoke-SpotifyCheck([int]$Number, [string]$Name, [scriptblock]$Body, [switch]$Needs176) {
    Invoke-Check $Number $Name {
        param([scriptblock]$Check, [bool]$Only176)
        if ($script:spotifySkip) { throw "SKIP: $($script:spotifySkip)" }
        try { & $Check }
        catch {
            if (-not $Only176) { throw }
            throw (Get-176Failure $_.Exception.Message $script:has176)
        }
    } -Arguments @($Body, [bool]$Needs176)
    # "Could not play" stops one check, not the ones that play something else.
    $script:halt = $null
}

function Invoke-Milestone9 {
    Restore-PlaybackProfile
    $since = Get-UnixNow
    $script:spotifyStarts = 0
    $script:spotifyHalt = ''
    $script:has176 = Test-LogHas176 ((& git -C (Split-Path -Parent $PSScriptRoot) log --format=%B) -join "`n")
    Log "this checkout $(if ($script:has176) { 'holds' } else { 'does not hold' }) #176"
    $connected = Get-PlaybackConnected
    # Read before the fresh library replaces the one that holds it.
    $gate = Read-GateHistory
    $script:spotifySkip = ''
    if (-not $connected) { $script:spotifySkip = $script:NotConnected }
    elseif ((Get-GateWait $gate (Get-UnixNow)) -lt 0) { $script:spotifySkip = "the app's safety gate has stopped Spotify playback" }

    $script:app = Start-App $opts.ExePath @('--list')
    Log 'launched'
    Start-Sleep 5
    # The seed needs two YouTube songs: an 'All' search would put SoundCloud songs among them.
    Initialize-Playlist 2 'YouTube'
    Stop-App $script:app
    $script:app = $null
    $found = @(Get-PlaylistTracks | Where-Object { $_.Kind -ceq 'youtube' })
    if ($found.Count -lt 2) { throw 'the library does not hold the two YouTube songs' }
    $video = @(Invoke-Sql "SELECT source_id AS Id FROM track_sources WHERE kind = 'youtube' AND track_id = $(Format-Sql $found[1].Id)" query)[0]
    $match = [pscustomobject]@{ Id = $video.Id; Title = $found[1].Title; DurationMs = $found[1].DurationMs }
    $other = [pscustomobject]@{ Title = $found[0].Title; Artists = $script:songs[0].Artists }
    $script:songs = @(Get-SpotifySongs) + @($other)
    Invoke-Sql ((@(New-SpotifySeedSql $match $found[0].Id) + @(New-GateRestoreSql $gate)) -join "`n") exec
    Log 'throwaway library filled with 2 Spotify songs and 1 YouTube song'
    Start-Kept
    Open-Panels

    # Requests: one Spotify start (the web player loads row 1 and its licence); the YouTube Music stream of a song
    # resolved ahead.
    Invoke-SpotifyCheck 1 'A Spotify song plays in the web player' {
        $took = Confirm-FirstSong
        $from = (Get-Player).Position
        try { $null = Wait-Until { (Get-Player).Position -ge $from + 3000 } 15 'progress' }
        catch { throw "the progress stopped ($(Now))" }
        $window = @(Get-SpotifyWindow $script:app)
        if ($window.Count -ne 1) { throw "$($window.Count) Spotify player windows" }
        if ($window[0].Visible) { throw 'the Spotify player window is visible' }
        "playing after $(Format-Seconds $took), the player bar names Spotify, progress moved 3 s on, one hidden player window"
    }

    # Requests: none beyond the song already loaded.
    Invoke-SpotifyCheck 2 'Pause and resume a Spotify song' -Needs176 {
        $null = Confirm-FirstSong
        Press-Player 'Pause'; Wait-Button 'Play' 'pause'
        Start-Sleep 2
        $held = (Get-Player).Position
        Start-Sleep 4
        $v = Get-Player
        if ($v.Button -cne 'Play' -or [Math]::Abs($v.Position - $held) -gt 1000) { throw "did not stay paused ($(Now))" }
        Press-Player 'Play'
        $null = Wait-From 1 'Spotify'
        'paused, the position held for 4 s, played on from Spotify'
    }

    # Requests: none beyond the song already loaded (the page seeks within it).
    Invoke-SpotifyCheck 3 'Seek in a Spotify song' -Needs176 {
        $null = Confirm-FirstSong
        $target = Get-SeekTarget (Get-Player).Position
        (Get-Range (Get-Named 'Seek' 'Slider' (Get-Named 'Player' 'Group'))).SetValue($target)
        # Longer than the page may lag, so a seek it ignored has shown its old clock again.
        Start-Sleep 6
        $v = Get-Player
        if ($v.Position -lt $target -or $v.Position -gt $target + 20000) { throw "at $([int]$v.Position) ms 6 s after seeking to $([int]$target) ms" }
        $null = Wait-From 1 'Spotify'
        "sought to $([int]($target / 1000)) s and played on from there"
    }

    # Requests: one Spotify start (row 2, which has no match, so only the web player can play it).
    Invoke-SpotifyCheck 4 'Next goes to the next Spotify song in the same window' -Needs176 {
        $null = Confirm-FirstSong
        $before = @(Get-SpotifyWindow $script:app)
        Confirm-SecondSong
        Assert-Queue 3 'after Next'
        $after = @(Get-SpotifyWindow $script:app)
        if ($before.Count -ne 1 -or $after.Count -ne 1 -or $before[0].Handle -cne $after[0].Handle) { throw 'the player window was not kept' }
        'Next loaded row 2, which has no match, from Spotify in the same player window; the queue shows row 3'
    }

    # Requests: a Spotify start only if check 4 did not make it; the YouTube Music stream of row 3.
    Invoke-SpotifyCheck 5 'A Spotify song then a YouTube Music song, then no Spotify window' {
        Confirm-SecondSong
        if (@(Get-SpotifyWindow $script:app).Count -ne 1) { throw 'no player window while the Spotify song plays' }
        Seek-NearEnd
        # Long enough for the whole song, should the seek do nothing.
        Assert-Current 3 240
        $took = Wait-From 3 'YouTube Music'
        try { $null = Wait-Until { -not @(Get-SpotifyWindow $script:app).Count } 10 'window' }
        catch { throw 'the Spotify player window is still there 10 s into the YouTube Music song' }
        "the Spotify song ended, the YouTube Music song played on its own ($(Format-Seconds $took)) and the player window is gone"
    }

    # Requests: none; reads what the gate saved.
    Invoke-SpotifyCheck 8 'Spotify starts stayed inside the cap of a run' {
        if (-not $script:spotifyStarts) { throw 'SKIP: no Spotify song was started' }
        $problem = Get-StartProblem (Read-GateHistory) $since
        if ($problem) { throw $problem }
        "the script asked for $($script:spotifyStarts); the app counted no more than $($script:MaxSpotifyStarts)"
    }

    if (Test-Selected 6 $Only) {
        if ((Get-Player).Button -ceq 'Pause') { Press-Player 'Pause' }
        Stop-App $script:app
        $script:app = $null
    }
    # Requests: no Spotify request; the YouTube Music streams of the match and of a song resolved ahead.
    Invoke-Check 6 'Without the playback account the Spotify song plays its match' {
        $dir = Get-PlaybackProfileDir
        try {
            if ($connected) {
                # Out of reach, not deleted: the app counts an account only with its profile folder, and keeps the
                # sign-in. Put back below.
                $deadline = (Get-Date).AddSeconds(20)
                while ($true) {
                    try { Rename-Item -LiteralPath $dir -NewName "$(Split-Path -Leaf $dir).check-aside"; break }
                    catch { if ((Get-Date) -gt $deadline) { throw 'could not set the playback profile aside' }; Start-Sleep -Milliseconds 500 }
                }
            }
            $before = Read-GateHistory
            Start-Kept
            Open-Panels
            Open-SpotifyPlaylist
            Press-Named (PlayName 1)
            Assert-Current 1
            $took = Wait-From 1 'YouTube Music'
            if (@(Get-SpotifyWindow $script:app).Count) { throw 'a Spotify player window opened' }
            Press-Player 'Pause'; Wait-Button 'Play' 'pause'
            if ((Read-GateHistory) -cne $before) { throw 'the gate counted something' }
            $how = if ($connected) { 'its profile set aside' } else { 'none connected' }
            "playback account $($how): the song played its match from YouTube Music after $(Format-Seconds $took), no player window, nothing counted by the gate"
        } finally {
            try { if ($script:app) { Stop-App $script:app; $script:app = $null } }
            finally { Restore-PlaybackProfile }
        }
    }
    $script:halt = $null

    Invoke-Check 7 'The Spotify window stays muted off the requested song' {
        throw "SKIP: WebView2's mute state cannot be read from outside the app, and runs are at volume 0; only the Rust tests of the driver cover it"
    }
}
