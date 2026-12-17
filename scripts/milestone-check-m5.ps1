# The Milestone 5 (Spotify import) checks of milestone-check.ps1, which dot-sources this file.
#
# The import itself needs a Spotify sign-in, so it is not repeated here: the throwaway library of a --list run is
# filled with the rows an import and matching leave behind, then the app is started on it with --keep-list. Five
# songs: 1 and 3 matched well, 2 without a match, 4 and 5 doubtful. Every one of them is settled, so nothing waits
# to be matched and no request goes to Spotify.

$script:ImportedPlaylist = 'Imported check'
$script:FixtureArtist = 'Check artist'

# The five imported songs, matched to four YouTube songs (Id, DurationMs, Title).
function Get-FixtureSongs([object[]]$Videos) {
    if (@($Videos).Count -lt 4) { throw "the fixture needs 4 videos, got $(@($Videos).Count)" }
    $plan = @(@(0, 'good'), @($null, 'none'), @(1, 'good'), @(2, 'doubtful'), @(3, 'doubtful'))
    foreach ($n in 1..5) {
        $at, $match = $plan[$n - 1]
        $video = if ($null -ne $at) { $Videos[$at] }
        [pscustomobject]@{
            Title          = "Check song $n"
            Artists        = $script:FixtureArtist
            Match          = $match
            Video          = if ($video) { [string]$video.Id } else { '' }
            DurationMs     = if ($video) { [int]$video.DurationMs } else { 180000 }
            CandidateTitle = if ($video) { [string]$video.Title } else { '' }
        }
    }
}

function Format-Sql([string]$Text) { "'" + $Text.Replace("'", "''") + "'" }

# The rows an import of $Songs and the matching of them leave behind. The playlist holds the first three. The sample
# playlist goes, so the five songs are all that is imported.
function New-SeedSql([object[]]$Songs) {
    "DELETE FROM playlists WHERE id = 'long-haul';"
    'DELETE FROM streams;'
    'INSERT INTO spotify_import (id, run, next_offset, total, finished, liked_done, list_done)'
    "  VALUES (1, 1, $($Songs.Count), $($Songs.Count), 1, 1, 1);"
    $playlist = '00000000-0000-4000-8000-0000000000ff'
    "INSERT INTO playlists (id, name, spotify_id) VALUES ('$playlist', $(Format-Sql $script:ImportedPlaylist), 'checkplaylist00000001');"
    for ($i = 0; $i -lt $Songs.Count; $i++) {
        $song = $Songs[$i]
        $id = '00000000-0000-4000-8000-{0:d12}' -f ($i + 1)
        $spotify = 'checksong{0:d13}' -f ($i + 1)
        $artists = Format-Sql (ConvertTo-Json @($song.Artists) -Compress)
        "INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('$id', $(Format-Sql $song.Title), $artists, $($song.DurationMs));"
        "INSERT INTO track_sources (kind, source_id, track_id) VALUES ('spotify', '$spotify', '$id');"
        "INSERT INTO spotify_likes (track_id, run, position) VALUES ('$id', 1, $i);"
        if ($i -lt 3) { "INSERT INTO playlist_entries (playlist_id, position, track_id) VALUES ('$playlist', $i, '$id');" }
        if ($song.Match -eq 'none') {
            "INSERT INTO spotify_unmatched (source_id) VALUES ('$spotify');"
            continue
        }
        # A doubtful match: too far off in length and below the overall score the review list asks for.
        $length, $overall = if ($song.Match -eq 'doubtful') { 50, 70 } else { 100, 100 }
        'INSERT INTO matches (from_kind, from_id, to_kind, to_id, artist_score, title_score, duration_score, overall_score,'
        '  to_title, to_artists, to_duration_ms)'
        "  VALUES ('spotify', '$spotify', 'youtube', $(Format-Sql $song.Video), 100, 100, $length, $overall,"
        "  $(Format-Sql $song.CandidateTitle), $artists, $($song.DurationMs));"
    }
}

# Which review buttons each song has, from the button names, as '2:find 4:accept,play,replace'.
function Format-Review([string[]]$Names) {
    $found = @{}
    foreach ($n in $Names) {
        if ($n -cmatch '^(Play|Accept|Replace) the match for Check song (\d+)$') { $found[[int]$Matches[2]] += @($Matches[1].ToLower()) }
        elseif ($n -cmatch '^Find a song for Check song (\d+)$') { $found[[int]$Matches[1]] += @('find') }
    }
    if (-not $found.Count) { return 'none' }
    @($found.Keys | Sort-Object | ForEach-Object { "$($_):$(@($found[$_] | Sort-Object) -join ',')" }) -join ' '
}

# Whether the notices sampled over a skip were one and the same, naming the song without a match.
function Test-OneNotice([object[]]$Samples, [string]$Title) {
    $want = "No match for $([char]0x201C)$Title$([char]0x201D) on YouTube Music."
    $seen = $false
    foreach ($sample in $Samples) {
        $now = @($sample)
        if (-not $now.Count) { continue }
        if ($now.Count -ne 1 -or $now[0] -cne $want) { return $false }
        $seen = $true
    }
    $seen
}

# What is wrong with the kept matches after song 4 was accepted and song 5 replaced, or nothing.
function Get-CorrectionProblem([object[]]$Rows, [object[]]$Songs) {
    $four = @($Rows | Where-Object title -CEQ $Songs[3].Title)
    $five = @($Rows | Where-Object title -CEQ $Songs[4].Title)
    if ($four.Count -ne 1 -or $five.Count -ne 1) { return 'the library does not hold one match each for songs 4 and 5' }
    if ($four[0].manual -ne 1 -or $four[0].video -cne $Songs[3].Video) { return 'the match of song 4 is not kept as accepted' }
    if ($five[0].manual -ne 1 -or $five[0].video -ceq $Songs[4].Video) { return 'the match of song 5 is not kept as replaced' }
    ''
}

# How many Credential Manager targets belong to a service, by 'cmdkey /list' lines. Only target names are read.
function Measure-Targets([string[]]$Lines, [string]$Service) {
    @($Lines | Where-Object { $_ -match ('target=\S*\.' + [regex]::Escape($Service) + '(-list)?\s*$') }).Count
}

# ---- Driver ----
function Invoke-Sql([string]$Sql, [ValidateSet('exec', 'query')][string]$Mode) {
    $file = Join-Path $opts.OutDir 'statement.sql'
    [IO.File]::WriteAllText($file, $Sql, [Text.UTF8Encoding]::new($false))
    $db = Join-Path ([IO.Path]::GetTempPath()) 'lumen-list/library.db'
    $out = & node --no-warnings (Join-Path $PSScriptRoot 'milestone-check-db.mjs') $db $file $Mode
    if ($LASTEXITCODE -ne 0) { throw "the library $Mode failed" }
    if ($Mode -eq 'query') { [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String(@($out)[-1])) | ConvertFrom-Json }
}

function Get-ButtonNames { @(Find-All $script:app 'Button' | ForEach-Object { $_.Current.Name }) }

function Open-LibraryPart([string]$Part) {
    Press-Named 'Library' 'Hyperlink'
    (Get-Pattern (Get-Named $Part 'RadioButton') 'SelectionItem').Select()
}

function Start-Imported([int]$Row) {
    Open-LibraryPart 'Imported from Spotify'
    Press-Named (PlayName $Row)
    Assert-Current $Row
}

# Waits until the review list shows exactly these buttons.
function Assert-Review([string]$Want, [string]$What) {
    $seen = @{ got = '' }
    try { $null = Wait-Until { $seen.got = Format-Review (Get-ButtonNames); $seen.got -ceq $Want } 15 'review' }
    catch { throw "$What - review list shows '$($seen.got)', expected '$Want'" }
}

function Get-Corrections {
    @(Invoke-Sql ("SELECT t.title, m.to_id AS video, m.manual FROM matches m JOIN track_sources s " +
            "ON s.kind = m.from_kind AND s.source_id = m.from_id JOIN tracks t ON t.id = s.track_id WHERE m.from_kind = 'spotify'") query)
}

function Start-Kept {
    $script:app = Start-App $opts.ExePath @('--list', '--keep-list')
    Log 'launched on the kept library'
    Start-Sleep 5
    (Get-Range (Get-Slider $script:app '^Volume$')).SetValue(0)
}

# One search for four songs on a fresh throwaway library, which is then filled and opened again.
function Initialize-Fixture {
    $script:app = Start-App $opts.ExePath @('--list')
    Log 'launched'
    Start-Sleep 5
    Initialize-Playlist 4
    Stop-App $script:app
    $script:app = $null
    $videos = @(Invoke-Sql ("SELECT s.source_id AS Id, t.duration_ms AS DurationMs, t.title AS Title FROM playlists p " +
            "JOIN playlist_entries e ON e.playlist_id = p.id JOIN tracks t ON t.id = e.track_id " +
            "JOIN track_sources s ON s.track_id = t.id AND s.kind = 'youtube' WHERE p.name = $(Format-Sql $Playlist) ORDER BY e.position") query)
    $script:songs = @(Get-FixtureSongs $videos)
    Invoke-Sql ((New-SeedSql $script:songs) -join "`n") exec
    Log 'throwaway library filled with 5 imported songs'
    Start-Kept
}

function Invoke-Milestone5 {
    Initialize-Fixture
    $songs = $script:songs

    Invoke-Check 1 'Library lists the songs imported from Spotify' {
        Open-LibraryPart 'Imported from Spotify'
        $null = Get-Named (PlayName 5) 'Button'
        $want = @(1, 3, 4, 5 | ForEach-Object { PlayName $_ })
        $got = @(Get-ButtonNames | Where-Object { $_ -cmatch '^Play Check song ' })
        if (-not (Test-SameList $want $got)) { throw "$($got.Count) rows can be played, expected songs 1,3,4,5 in order" }
        $names = @(Find-All $script:app | ForEach-Object { $_.Current.Name })
        if (-not @($names | Where-Object { $_ -cmatch '\b5 songs\b' }).Count) { throw 'the list does not say 5 songs' }
        foreach ($row in 1..5) { if (-not @($names | Where-Object { $_.Contains((Title $row)) }).Count) { throw "row $row is not listed" } }
        if (@($names | Where-Object { $_ -cmatch 'Not matched yet' }).Count -lt 1) { throw 'the song without a match is not marked' }
        '5 songs listed in order; 1,3,4,5 can be played, 2 is marked as without a match'
    }

    Invoke-Check 2 'Imported playlist is in the sidebar and read-only' {
        # The app's own playlist first: its controls show that their absence below means something.
        Press-Named "$Playlist, playlist" 'Hyperlink'
        $null = Get-Named 'Rename' 'Button'
        $null = Wait-Until { @(Get-ButtonNames | Where-Object { $_ -cmatch '^Remove .+ from this playlist$' }).Count } 15 'an own playlist shows no remove buttons'
        Press-Named "$($script:ImportedPlaylist), playlist from Spotify" 'Hyperlink'
        $null = Get-Named (PlayName 3) 'Button'
        $null = Get-Named 'Playlist from Spotify' 'Text'
        $edit = @(Get-ButtonNames | Where-Object { $_ -cmatch '^(Rename|Move .+|Remove .+ from this playlist)$' })
        if ($edit.Count) { throw "$($edit.Count) rename, remove or reorder control(s) on the imported playlist" }
        Press-Named "Add $(Title 1) to a playlist"
        $null = Get-Named 'Name of a new playlist' 'Edit'
        $choices = Get-ButtonNames
        if (-not @($choices | Where-Object { $_ -cmatch "^$Playlist\s*\d+ tracks?$" }).Count) { throw 'the picker does not offer the own playlist' }
        $offered = @($choices | Where-Object { $_ -cmatch "^$($script:ImportedPlaylist)\s*\d+ tracks?$" })
        Press-Named 'Close'
        if ($offered.Count) { throw 'the picker offers adding songs to the imported playlist' }
        'listed as from Spotify; no rename, remove or reorder control (an own playlist has them); the picker does not offer it'
    }

    Invoke-Check 3 'A matched Spotify song plays as its YouTube Music item' {
        Start-Imported 1
        $took = Wait-Playing 1
        $seen = @{ ids = @() }
        try { $null = Wait-Until { $seen.ids = @(Invoke-Sql "SELECT source_id FROM streams WHERE kind = 'youtube'" query | ForEach-Object source_id); $songs[0].Video -cin $seen.ids } 10 'stream' }
        catch { throw "no stream is kept for the matched item ($($seen.ids.Count) kept)" }
        "song 1 playing after $(Format-Seconds $took); the stream resolved for it is its matched YouTube item's"
    }

    Invoke-Check 4 'Reaching a song without a match skips it with one notice' {
        if ((Get-Player).Title -cne (Title 1)) { Start-Imported 1 }
        $null = Wait-Playing 1
        if (@(Find-All $script:app 'Text' | Where-Object { $_.Current.Name -cmatch 'No match for |is not matched yet' }).Count) { throw 'a skip notice shows already' }
        Seek-NearEnd
        $samples = [Collections.Generic.List[object]]::new()
        $seen = @{ first = $null; playing = $null }
        $clock = [Diagnostics.Stopwatch]::StartNew()
        while ($clock.Elapsed.TotalSeconds -lt 60) {
            $samples.Add(@(Find-All $script:app 'Text' | ForEach-Object { $_.Current.Name } | Where-Object { $_ -cmatch 'No match for |is not matched yet' }))
            $v = Get-Player
            if ($v) {
                if ($v.Status -ceq 'Could not play') { $script:halt = 'a song could not be played'; throw $script:halt }
                if ($v.Title -ceq (Title 2)) { throw 'the song without a match became current' }
                if ($v.Title -ceq (Title 3) -and $v.Button -ceq 'Pause' -and -not $v.Status) {
                    if ($null -eq $seen.first) { $seen.first = $v.Position }
                    elseif ($null -eq $seen.playing -and $v.Position -gt $seen.first) { $seen.playing = $clock.Elapsed.TotalSeconds }
                }
            }
            # A little longer once it plays, in case a second notice follows.
            if ($null -ne $seen.playing -and $clock.Elapsed.TotalSeconds -ge $seen.playing + 3) { break }
            Start-Sleep -Milliseconds 200
        }
        if ($null -eq $seen.playing) { throw "song 3 did not start playing in 60 s ($(Now))" }
        if (-not (Test-OneNotice $samples.ToArray() (Title 2))) { throw 'not exactly one notice for song 2' }
        # Paused, so that nothing more is resolved.
        Press-Player 'Pause'; Wait-Button 'Play' 'pause'
        'song 1 ended, one notice for song 2, song 3 playing'
    }
    # The checks left resolve nothing, so a song that could not be played does not stop them.
    $script:halt = $null

    Invoke-Check 5 'Review matches lists the doubtful matches' {
        Open-LibraryPart 'Review matches'
        Assert-Review '2:find 4:accept,play,replace 5:accept,play,replace' 'on opening'
        'doubtful songs 4 and 5 with play, accept and replace; song 2 with "Find a song"; songs 1 and 3 not listed'
    }

    Invoke-Check 6 'Accept and replace work and survive a restart' {
        Open-LibraryPart 'Review matches'
        Press-Named "Accept the match for $(Title 4)"
        Assert-Review '2:find 5:accept,play,replace' 'after Accept'
        Press-Named "Replace the match for $(Title 5)"
        # One search, for the text of the setup's search: the made-up title would find nothing fitting.
        (Get-Pattern (Get-Named 'Search YouTube Music' 'Edit') 'Value').SetValue($Query)
        Start-Sleep -Milliseconds 500
        Press-Named 'Search'
        $old = "Use $($songs[4].CandidateTitle)"
        $found = @{}
        $null = Wait-Until { $found.use = @(Get-ButtonNames | Where-Object { $_ -clike 'Use *' -and $_ -cne $old })[0]; $found.use } 30 'the replacement search showed no other song'
        Press-Named $found.use
        $null = Wait-Until { -not (Find-Named 'Search YouTube Music' 'Edit') } 10 'the replace dialog stayed open'
        Assert-Review '2:find' 'after Replace'
        $problem = Get-CorrectionProblem (Get-Corrections) $songs
        if ($problem) { throw "before the restart: $problem" }
        Stop-App $script:app
        $script:app = $null
        Start-Kept
        Open-LibraryPart 'Review matches'
        Assert-Review '2:find' 'after the restart'
        $problem = Get-CorrectionProblem (Get-Corrections) $songs
        if ($problem) { throw "after the restart: $problem" }
        'accepted song 4, replaced song 5 from one search; both kept and off the list after a restart'
    }

    if ($script:app) {
        Stop-App $script:app
        $script:app = $null
        Log 'closed'
    }
    Invoke-Check 7 'No Spotify sign-in in Credential Manager' {
        $lines = @(& cmdkey.exe /list)
        if ($LASTEXITCODE -ne 0) { throw 'cmdkey could not list the targets' }
        if (-not (Measure-Targets $lines 'lumen-youtube-music')) { throw 'the listing shows no Lumen target at all, so it proves nothing' }
        $count = Measure-Targets $lines 'lumen-spotify'
        if ($count) { throw "$count Spotify target(s) are stored" }
        'target names only: no lumen-spotify or lumen-spotify-list entry (the YouTube Music ones are listed)'
    }
}
