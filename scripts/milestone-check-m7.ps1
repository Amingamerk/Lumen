# The Milestone 7 (SoundCloud) checks of milestone-check.ps1, which dot-sources this file and milestone-check-m5.ps1,
# whose library and restart helpers are shared.
#
# A --list run keeps its SoundCloud sign-in apart from the user's, so SoundCloud has to be connected once by hand in
# such a run (lumen.exe --list, Connect, close). Without it every check is skipped. Sign-ins and imports are not
# repeated here: nothing the user has liked or listed is read.
#
# At most one SoundCloud search for check 1, one YouTube Music search for check 3 and one by matching for check 5,
# and streams for at most the first SoundCloud song, the YouTube Music song and the matched song.

$script:SkipPlaylist = 'Skip check'

# The text Lumen shows instead of searching a service that is not connected, as the reason to skip. Nothing when
# there is no such text.
function Get-SignInProblem([string[]]$Names, [ValidateSet('SoundCloud', 'YouTube Music')][string]$Service) {
    if ($Service -eq 'SoundCloud') {
        if ($Names -ccontains 'Connect SoundCloud to search it' -or $Names -ccontains 'Your SoundCloud session expired') {
            return 'SoundCloud is not connected for --list runs: start lumen.exe --list, connect it, close it and rerun'
        }
    } elseif ($Names -ccontains 'Sign in to search YouTube Music' -or $Names -ccontains 'Your session expired') {
        return 'YouTube Music is not signed in'
    }
    ''
}

# What is wrong with the source badges of a SoundCloud result list, or nothing.
function Get-BadgeProblem([string[]]$TextNames, [int]$Songs) {
    $badges = @($TextNames | Where-Object { $_ -ceq 'SC' }).Count
    $others = @($TextNames | Where-Object { $_ -cin 'YT', 'SP' }).Count
    if ($others) { return "$others row(s) carry another service's badge" }
    if ($badges -lt $Songs) { return "$badges SoundCloud badge(s) for $Songs songs" }
    ''
}

# The first song whose title differs from -Title, as buttons are found by title.
function Select-OtherSong([object[]]$Songs, [string]$Title) {
    @($Songs | Where-Object { $_.Title -ine $Title })[0]
}

# The notices a skip or a refusal shows. A greyed row's own reason ("Preview only") is none of them.
function Select-SkipNotices([string[]]$Names) {
    $quoted = [char]0x201C
    @($Names | Where-Object {
            $_ -cmatch "^Lumen skipped |^No match for $quoted|^SoundCloud (only lets|does not let) Lumen play |^$quoted.+ (is no longer|is not available here|is not matched yet)"
        })
}

# A playlist holding the SoundCloud song -TrackId first and last, with a removed and a preview-only one between.
function New-SkipSeedSql([string]$TrackId) {
    $playlist = '00000000-0000-4000-8000-0000000000fe'
    "INSERT INTO playlists (id, name) VALUES ('$playlist', $(Format-Sql $script:SkipPlaylist));"
    $n = 0
    $middle = foreach ($row in @(@('Check removed song', 'gone'), @('Check preview song', 'preview'))) {
        $n++
        $id = '00000000-0000-4000-8000-{0:d12}' -f (100 + $n)
        # No SoundCloud song has such an id, and a song marked so is never asked for.
        $source = '9990000000000{0:d2}' -f $n
        "INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('$id', $(Format-Sql $row[0]), $(Format-Sql (ConvertTo-Json @($script:FixtureArtist) -Compress)), 180000);"
        "INSERT INTO track_sources (kind, source_id, track_id) VALUES ('soundcloud', '$source', '$id');"
        "INSERT INTO soundcloud_playability (source_id, unplayable) VALUES ('$source', '$($row[1])');"
        "INSERT INTO playlist_entries (playlist_id, position, track_id) VALUES ('$playlist', $n, '$id');"
    }
    $middle
    foreach ($position in 0, 3) {
        "INSERT INTO playlist_entries (playlist_id, position, track_id) VALUES ('$playlist', $position, $(Format-Sql $TrackId));"
    }
}

# An imported Spotify song named like -Song (Title, ArtistsJson, DurationMs) that YouTube Music had nothing for, so
# matching owes it its one SoundCloud search.
function New-FallbackSeedSql($Song) {
    $id = '00000000-0000-4000-8000-000000000201'
    $spotify = 'checkfallback00000001'
    'INSERT INTO spotify_import (id, run, next_offset, total, finished, liked_done, list_done)'
    '  VALUES (1, 1, 1, 1, 1, 1, 1);'
    "INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('$id', $(Format-Sql $Song.Title), $(Format-Sql $Song.ArtistsJson), $([int]$Song.DurationMs));"
    "INSERT INTO track_sources (kind, source_id, track_id) VALUES ('spotify', '$spotify', '$id');"
    "INSERT INTO spotify_likes (track_id, run, position) VALUES ('$id', 1, 0);"
    "INSERT INTO spotify_unmatched (source_id) VALUES ('$spotify');"
}

# Where the one SoundCloud search stands, from the seeded song's rows: 'matched', 'none' (searched, nothing fits),
# 'failed' or nothing while it is still to come.
function Get-FallbackState($Row) {
    if ($Row.matched -ceq 'soundcloud') { return 'matched' }
    if ($Row.failures -gt 0) { return 'failed' }
    if ($Row.tried -eq 1) { return 'none' }
    ''
}

# ---- Driver ----
function Get-Names([string]$TypeName) { @(Find-All $script:app $TypeName | ForEach-Object { $_.Current.Name }) }

function Select-Chip([string]$Name) { (Get-Pattern (Get-Named $Name 'RadioButton') 'SelectionItem').Select() }

# Chooses a source chip and searches once. Returns the songs found; a service that is not connected skips.
function Search-Source([string]$Chip, [string]$Service) {
    Select-Chip $Chip
    Start-Sleep 2
    $problem = Get-SignInProblem (Get-Names) $Service
    if ($problem) { throw "SKIP: $problem" }
    if (-not (Submit-Search $script:app $Query '^Add .+ to a playlist$')) {
        $problem = Get-SignInProblem (Get-Names) $Service
        if ($problem) { throw "SKIP: $problem" }
        throw "the $Service search showed no songs"
    }
    Start-Sleep 3
    $names = Get-ButtonNames
    $count = @($names | Where-Object { $_ -cmatch '^Add .+ to a playlist$' }).Count
    Log "$Service search done, $count song rows shown"
    @(Select-Songs $names -Count ([Math]::Min(2, $count)))
}

function Open-Panels {
    (Get-Range (Get-Slider $script:app '^Volume$')).SetValue(0)
    $queue = Get-Named 'Queue' 'Button' (Get-Named 'Player' 'Group')
    (Get-Pattern $queue 'ExpandCollapse').Expand()
    $null = Get-Named 'Queue' 'Group'
}

function Get-PlaylistTracks {
    @(Invoke-Sql ("SELECT t.id AS Id, t.title AS Title, t.artists AS ArtistsJson, t.duration_ms AS DurationMs, s.kind AS Kind " +
            "FROM playlists p JOIN playlist_entries e ON e.playlist_id = p.id JOIN tracks t ON t.id = e.track_id " +
            "JOIN track_sources s ON s.track_id = t.id WHERE p.name = $(Format-Sql $Playlist) ORDER BY e.position") query)
}

function Invoke-Milestone7 {
    $script:app = Start-App $opts.ExePath @('--list')
    Log 'launched'
    Start-Sleep 5
    Open-Panels
    Press-Named 'Search' 'Hyperlink'
    # Songs only for the YouTube Music search later; chosen while there is no query, so nothing is asked.
    Select-Chip 'Songs'
    Start-Sleep 1

    # Every check needs the SoundCloud song of this search, so it runs whichever check was asked for.
    $found = @{ songs = @(); badges = ''; error = '' }
    try {
        $found.songs = @(Search-Source 'SoundCloud' 'SoundCloud')
        $found.badges = Get-BadgeProblem (Get-Names 'Text') (@(Get-ButtonNames | Where-Object { $_ -cmatch '^Play .+ by ' }).Count)
    } catch { $found.error = $_.Exception.Message }

    Invoke-Check 1 'A SoundCloud search shows songs with the SoundCloud badge' {
        if ($found.error) { throw $found.error }
        if ($found.badges) { throw $found.badges }
        'one search; songs listed, each with the SC badge and none with another'
    }
    if ($found.error) {
        $why = if ($found.error -like 'SKIP: *') { $found.error } else { 'SKIP: not run: the SoundCloud search gave no song' }
        foreach ($check in @(
                @(2, 'A SoundCloud song plays'), @(3, 'A mixed queue plays back to back'),
                @(4, 'Removed and preview-only songs are greyed and skipped'), @(5, 'A Spotify song plays from its SoundCloud match'))) {
            Invoke-Check $check[0] $check[1] { throw $why }
        }
        return
    }

    $cloud = $found.songs[0]
    $script:songs = @($cloud)
    Add-ToPlaylist 1
    $youtube = @{ problem = '' }
    if (Test-Selected 3 $Only) {
        try {
            $other = Select-OtherSong @(Search-Source 'YouTube' 'YouTube Music') $cloud.Title
            if (-not $other) { throw 'the YouTube Music search gave no song with another title' }
            $script:songs = @($cloud, $other)
            Add-ToPlaylist 2
        } catch { $youtube.problem = $_.Exception.Message }
    }

    Invoke-Check 2 'A SoundCloud song plays' {
        Start-Row 1
        $took = Wait-Playing 1
        $from = (Get-Player).Position
        try { $null = Wait-Until { (Get-Player).Position -ge $from + 3000 } 15 'progress' }
        catch { throw "the progress stopped ($(Now))" }
        "playing after $(Format-Seconds $took) and progress moved 3 s on, volume 0"
    }

    Invoke-Check 3 'A mixed queue plays back to back' {
        if ($youtube.problem) { throw $youtube.problem }
        Start-Row 1
        $null = Wait-Playing 1
        Assert-Queue 2 'mixed queue'
        Seek-NearEnd
        Assert-Current 2 45
        $took = Wait-Playing 2
        Assert-Queue @() 'after the first song ended'
        "the SoundCloud song ended and the YouTube Music song played on its own ($(Format-Seconds $took) after it became current)"
    }
    # The checks left use other songs or another launch.
    $script:halt = $null

    if (-not ((Test-Selected 4 $Only) -or (Test-Selected 5 $Only))) { return }
    if ((Get-Player).Button -ceq 'Pause') { Press-Player 'Pause' }
    Stop-App $script:app
    $script:app = $null
    $kept = @(Get-PlaylistTracks | Where-Object { $_.Kind -ceq 'soundcloud' })[0]
    if (-not $kept) { throw 'the library does not hold the SoundCloud song' }
    $sql = @(New-SkipSeedSql $kept.Id)
    # Seeded only when asked for: the app searches for it as soon as it starts.
    if (Test-Selected 5 $Only) { $sql += @(New-FallbackSeedSql $kept) }
    Invoke-Sql ($sql -join "`n") exec
    Log 'throwaway library seeded'
    Start-Kept
    Open-Panels

    # First, as the search for it starts with the app.
    Invoke-Check 5 'A Spotify song plays from its SoundCloud match' {
        $seen = @{ state = '' }
        $ask = "SELECT u.soundcloud_tried AS tried, u.soundcloud_failures AS failures, m.to_kind AS matched " +
            "FROM track_sources s LEFT JOIN spotify_unmatched u ON u.source_id = s.source_id " +
            "LEFT JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id " +
            "WHERE s.kind = 'spotify' AND s.source_id = 'checkfallback00000001'"
        try { $null = Wait-Until { $seen.state = Get-FallbackState (@(Invoke-Sql $ask query)[0]); $seen.state } 60 'search' 1000 }
        catch { throw 'matching did not search SoundCloud for the song within 60 s' }
        if ($seen.state -eq 'failed') { throw 'the SoundCloud search gave no usable answer' }
        if ($seen.state -eq 'none') { throw 'the SoundCloud search found no match for the song' }
        $script:songs = @($cloud)
        Open-LibraryPart 'Imported from Spotify'
        Press-Named (PlayName 1)
        $took = Wait-Playing 1
        Press-Player 'Pause'; Wait-Button 'Play' 'pause'
        "matched on SoundCloud by one search and playing after $(Format-Seconds $took)"
    }
    $script:halt = $null

    Invoke-Check 4 'Removed and preview-only songs are greyed and skipped' {
        $removed = [pscustomobject]@{ Title = 'Check removed song'; Artists = $script:FixtureArtist }
        $preview = [pscustomobject]@{ Title = 'Check preview song'; Artists = $script:FixtureArtist }
        $script:songs = @($cloud, $removed, $preview)
        Press-Named "$($script:SkipPlaylist), playlist" 'Hyperlink'
        $null = Get-Named "Remove $($removed.Title) from this playlist" 'Button'
        $names = Get-Names
        foreach ($reason in 'No longer on SoundCloud', 'Preview only') {
            if (-not @($names | Where-Object { $_.Contains($reason) }).Count) { throw "no row says '$reason'" }
        }
        $offered = @(2, 3 | Where-Object { $names -ccontains (PlayName $_) -or $names -ccontains "Add $(Title $_) to the queue" })
        if ($offered.Count) { throw "row(s) $($offered -join ',') can still be played or queued" }
        Press-Named (PlayName 1)
        $null = Wait-Playing 1
        Assert-Queue 2, 3, 1 'before the skip'
        if (@(Select-SkipNotices (Get-Names 'Text')).Count) { throw 'a skip notice shows already' }
        Seek-NearEnd
        $seen = @{ notices = 0; first = $null; playing = $null }
        $clock = [Diagnostics.Stopwatch]::StartNew()
        while ($clock.Elapsed.TotalSeconds -lt 60) {
            $seen.notices += @(Select-SkipNotices (Get-Names 'Text')).Count
            $v = Get-Player
            if ($v) {
                if ($v.Status -ceq 'Could not play') { throw 'playback stopped instead of skipping' }
                if ($v.Title -cin $removed.Title, $preview.Title) { throw 'an unplayable song became current' }
                # The last entry is the same song again: it is current once nothing waits.
                if (-not @(Get-Queue).Count -and $v.Button -ceq 'Pause' -and -not $v.Status -and $v.Position -lt $v.Duration - 10000) {
                    if ($null -eq $seen.first) { $seen.first = $v.Position }
                    elseif ($null -eq $seen.playing -and $v.Position -gt $seen.first) { $seen.playing = $clock.Elapsed.TotalSeconds }
                }
            }
            # A little longer once it plays, in case a notice follows.
            if ($null -ne $seen.playing -and $clock.Elapsed.TotalSeconds -ge $seen.playing + 3) { break }
            Start-Sleep -Milliseconds 200
        }
        if ($null -eq $seen.playing) { throw "the song after the two did not start playing in 60 s ($(Now))" }
        if ($seen.notices) { throw 'a notice showed for a greyed song' }
        Press-Player 'Pause'; Wait-Button 'Play' 'pause'
        'rows say "No longer on SoundCloud" and "Preview only" and offer no play; the queue went past both to the next song with no notice'
    }
}
