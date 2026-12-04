# The Milestone 6 (Recommendations) checks of milestone-check.ps1, which dot-sources this file, milestone-check-m5.ps1
# and milestone-check-m7.ps1, whose library and restart helpers are shared.
#
# YouTube Music has to be signed in (a --list run uses the user's sign-in for it); without it every check is
# skipped. SoundCloud and Spotify are not used.
#
# Request budget: one YouTube Music search and at most one radio request (check 1). Every later check reads what the
# library keeps. The seed paces out autoplay's refills for the whole run (radio_refill_at, which the app only lets a
# refill with requests pass once in 10 minutes), and the radio of check 1 is kept in the library, so a refill finds
# its seed answered. Streams are resolved only for the songs that play and the next one or two the app resolves
# ahead, around a dozen. Playback is muted, and each check pauses once it has seen what it needs.
#
# Launch 1 (--list, fresh library): Home is empty, one search fills a playlist with 8 songs, one plays (check 5), and
# Start radio on the last one asks YouTube Music once (check 1). The app is closed, the library is seeded
# (milestone-check-db.mjs, needs Node 24) with likes, plays and a short playlist, and reopened with --keep-list for
# checks 4, 2, 6 and 3, in that order: the ones that read Home first, as playing a song would move it.

$script:ShortPlaylist = 'Short list'
$script:RecsArtist = 'Check artist'
$script:PicksHeading = 'Up next from recommendations'
# The most a play may have listened for it to be a skip, as the app counts one (recs::WEIGHTS.skip_under_ms).
$script:SkipUnderMs = 30000
$script:DayMs = 86400000L

# Which of the 8 songs of the search plays which part. Row 8 is the radio seed and row 3 the song played first, so
# those two carry no signal. Three songs outside the kept radio carry the signals: a liked one, one by the same
# artist, and one played often and skipped. The next one starts the short list, which ends with the seed, so that
# autoplay's refill is seeded by a song whose radio is kept. The one after it is skipped.
function Select-RecsRoles([string[]]$Titles, [string[]]$RadioTitles) {
    if ($Titles.Count -lt 8) { throw "Select-RecsRoles needs 8 songs, got $($Titles.Count)" }
    # A song the radio holds is shown in Home's radio row, which would take it from the others.
    $clear = @(1, 2, 4, 5, 6, 7 | Where-Object { $Titles[$_ - 1] -notin $RadioTitles })
    if ($clear.Count -lt 3) { throw 'SKIP: the radio holds too many of the search results to keep three songs clear of it' }
    $others = @(1..7 | Where-Object { $_ -notin $clear[0..2] })
    [pscustomobject]@{
        Seed = 8; Played = 3
        Liked = $clear[0]; Artist = $clear[1]; Skippy = $clear[2]
        ShortA = $others[0]; SkipTest = $others[1]
    }
}

# The rows an earlier use of the app leaves: the liked song and the one by its artist share an artist; the seed was
# finished two hours ago; the skipped song was finished three times and skipped twice, all more than 30 days ago, so
# it rests; a short playlist holds one song and the seed; and refills that send requests are paced out for the next 19 minutes
# (the app lets one through only when the last was 10 minutes ago or more, and this one is set 9 minutes ahead).
function New-RecsSeedSql([object[]]$Songs, $Roles, [long]$NowMs) {
    $id = { param([int]$Row) Format-Sql $Songs[$Row - 1].Id }
    $artists = Format-Sql (ConvertTo-Json @($script:RecsArtist) -Compress)
    "UPDATE tracks SET artists = $artists WHERE id IN ($(& $id $Roles.Liked), $(& $id $Roles.Artist));"
    "INSERT INTO likes (track_id, liked_at) VALUES ($(& $id $Roles.Liked), $($NowMs - 3 * $script:DayMs));"
    $play = { param([int]$Row, [long]$Ago, [long]$Listened, [string]$End)
        "INSERT INTO history (track_id, started_at, listened_ms, end_reason) VALUES ($(& $id $Row), $($NowMs - $Ago), $Listened, '$End');"
    }
    & $play $Roles.Seed (2 * 3600000L) $Songs[$Roles.Seed - 1].DurationMs 'finished'
    $length = $Songs[$Roles.Skippy - 1].DurationMs
    foreach ($days in 40, 42, 44) { & $play $Roles.Skippy ($days * $script:DayMs) $length 'finished' }
    foreach ($days in 36, 37) { & $play $Roles.Skippy ($days * $script:DayMs) 4000 'skipped' }
    $list = '00000000-0000-4000-8000-0000000000fd'
    "INSERT INTO playlists (id, name) VALUES ('$list', $(Format-Sql $script:ShortPlaylist));"
    $position = 0
    foreach ($row in $Roles.ShortA, $Roles.Seed) {
        "INSERT INTO playlist_entries (playlist_id, position, track_id) VALUES ('$list', $position, $(& $id $row));"
        $position++
    }
    "INSERT OR REPLACE INTO settings (key, value) VALUES ('radio_refill_at', '$($NowMs + 9 * 60000)');"
}

# The recommendation rows Home shows, from its group names: 'because:<title>', 'more' and 'rediscover'.
function Select-RecsRows([string[]]$GroupNames) {
    foreach ($n in $GroupNames) {
        if ($n -cmatch '^Because you played (.+)$') { "because:$($Matches[1])" }
        elseif ($n -ceq 'More from artists you like') { 'more' }
        elseif ($n -ceq 'Rediscover') { 'rediscover' }
    }
}

# A card is the button 'Play <title>, <artists>'. The place of the first card of -Title, or -1.
function Find-Card([string[]]$Cards, [string]$Title) {
    for ($i = 0; $i -lt $Cards.Count; $i++) {
        if ($Cards[$i].StartsWith("Play $Title, ", [StringComparison]::Ordinal)) { return $i }
    }
    -1
}

# The longest of -Titles a card is of, as a title may hold commas and be the start of another.
function Find-CardTitle([string]$Card, [string[]]$Titles) {
    @($Titles | Where-Object { $Card.StartsWith("Play $_, ", [StringComparison]::Ordinal) } | Sort-Object Length -Descending)[0]
}

# What is wrong with the order of a row, or nothing: -High has to come before -Low.
function Get-RankProblem([string[]]$Cards, [string]$High, [string]$Low) {
    $a = Find-Card $Cards $High
    $b = Find-Card $Cards $Low
    if ($a -lt 0) { return 'the liked song is not in the row' }
    if ($b -lt 0) { return 'the skipped song is not in the row' }
    if ($a -gt $b) { return "the skipped song comes at place $($b + 1), before the liked one at place $($a + 1)" }
    ''
}

# What is wrong with the queue after the card at -Position was pressed, or nothing: the cards after it come first,
# in order. Picks may follow them.
function Get-FollowProblem([string[]]$Cards, [int]$Position, [string[]]$Queue) {
    $after = @($Cards | Select-Object -Skip ($Position + 1))
    for ($i = 0; $i -lt $after.Count; $i++) {
        if ($i -ge $Queue.Count -or -not $after[$i].StartsWith("Play $($Queue[$i]), ", [StringComparison]::Ordinal)) {
            return "the queue holds $i of the $($after.Count) cards after the one pressed, in order"
        }
    }
    ''
}

# What is wrong with the kept radios of the service after a second start of the radio of -Seed, or nothing: the same
# rows, the seed's with the expiry it had. A fresh answer is stored with a new expiry.
function Get-RadioKeptProblem([object[]]$Before, [object[]]$After, [string]$Seed) {
    $was = @($Before | Where-Object seed -CEQ $Seed)
    if ($was.Count -ne 1) { return 'no radio answer was kept before' }
    $now = @($After | Where-Object seed -CEQ $Seed)
    if ($now.Count -ne 1) { return 'the kept radio answer is gone' }
    if (@($After).Count -ne @($Before).Count) { return "$(@($After).Count) radio answers are kept, there were $(@($Before).Count)" }
    if ($now[0].expires_at -ne $was[0].expires_at) { return 'the kept radio answer was stored again, so it was asked for again' }
    ''
}

# What is wrong with a radio's Queue, or nothing: some song of the answer kept for the seed waits in it.
function Get-RadioQueueProblem([string[]]$Queue, [string[]]$Kept) {
    if (-not $Kept.Count) { return 'the kept answer holds no song, so the queue proves nothing' }
    if (-not $Queue.Count) { return 'the queue is empty' }
    if (-not @($Queue | Where-Object { $_ -in $Kept }).Count) { return 'no song of the kept answer waits in the queue' }
    ''
}

# What is wrong with a history row after Next, or nothing.
function Get-SkipProblem($Play) {
    if (-not $Play) { return 'no play of the song was recorded' }
    if (-not $Play.end_reason) { return 'the play has no end yet' }
    if ($Play.end_reason -cne 'skipped') { return "the play ended as '$($Play.end_reason)', not 'skipped'" }
    if ($Play.listened_ms -le 0 -or $Play.listened_ms -ge $script:SkipUnderMs) { return "the skip listened $($Play.listened_ms) ms, not under $($script:SkipUnderMs) ms" }
    ''
}

# The newest history row of a title after the row with id -After, or nothing.
function Select-NewPlay([object[]]$Rows, [string]$Title, [long]$After) {
    @($Rows | Where-Object { $_.id -gt $After -and $_.title -ceq $Title } | Sort-Object id -Descending)[0]
}

# Whether the Queue panel says where the picks start.
function Test-PicksMarked([string[]]$TextNames) { $TextNames -ccontains $script:PicksHeading }

# ---- Driver ----
function Get-RadioRows {
    @(Invoke-Sql "SELECT seed, expires_at, json_array_length(songs) AS songs FROM radios WHERE kind = 'youtube' ORDER BY seed" query)
}

function Get-RadioTitles([string]$Seed) {
    $ask = 'SELECT json_extract(j.value, ''$.title'') AS title FROM radios r, json_each(r.songs) j WHERE r.kind = ''youtube'' AND r.seed = ' + (Format-Sql $Seed)
    @(Invoke-Sql $ask query | ForEach-Object title)
}

function Get-RecsSongs {
    @(Invoke-Sql ("SELECT t.id AS Id, t.title AS Title, s.source_id AS Video, t.duration_ms AS DurationMs FROM playlists p " +
            "JOIN playlist_entries e ON e.playlist_id = p.id JOIN tracks t ON t.id = e.track_id " +
            "JOIN track_sources s ON s.track_id = t.id AND s.kind = 'youtube' WHERE p.name = $(Format-Sql $Playlist) ORDER BY e.position") query)
}

function Get-LastHistoryId { [long]@(Invoke-Sql 'SELECT COALESCE(MAX(id), 0) AS id FROM history' query)[0].id }

# The row is current and its sound moves on; for a song that no playlist row names (a pick or a radio song).
function Wait-PlayingTitle([string]$Title, [double]$Seconds = 60) {
    $seen = @{ first = $null }
    try {
        $null = Wait-Until {
            $null = Get-Resolvers
            $v = Get-Player
            if (-not $v) { return $false }
            if ($v.Status -ceq 'Could not play') { $script:halt = 'a song could not be played'; throw $script:halt }
            if ($v.Title -cne $Title -or $v.Button -cne 'Pause' -or $v.Status) { $seen.first = $null; return $false }
            if ($null -eq $seen.first) { $seen.first = $v.Position; return $false }
            $v.Position -gt $seen.first
        } $Seconds 'not playing'
    } catch {
        if ($script:halt) { throw }
        throw "the song did not start playing in $Seconds s ($(Now))"
    }
}

function Set-Repeat([string]$Want) {
    foreach ($i in 1..3) {
        $mode = (Get-Player).Repeat
        if ($mode -ceq $Want) { return }
        Press-Player $mode
        Start-Sleep -Milliseconds 800
    }
    throw "repeat did not reach '$Want' ($((Get-Player).Repeat))"
}

# Home's recommendation rows and their cards, as one visit shows them. Waits for the rows, which come a moment
# after the page.
function Read-HomeRecs {
    Press-Named 'Home' 'Hyperlink'
    $names = @{ groups = @() }
    $null = Wait-Until { $names.groups = @(Get-Names 'Group'); @(Select-RecsRows $names.groups).Count } 20 'Home showed no recommendation row in 20 s'
    Start-Sleep 2
    $groups = @(Get-Names 'Group')
    $cards = @{}
    foreach ($row in Select-RecsRows $groups) {
        $title = switch -Regex ($row) { '^because:(.+)$' { "Because you played $($Matches[1])" } '^more$' { 'More from artists you like' } default { 'Rediscover' } }
        $group = Get-Named $title 'Group'
        $cards[($row -replace ':.*$', '')] = @(Get-Descendants $group | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button } |
                ForEach-Object { $_.Current.Name } | Where-Object { $_ -cmatch '^Play ' })
    }
    [pscustomobject]@{ Rows = @(Select-RecsRows $groups); Cards = $cards }
}

function Invoke-Milestone6 {
    $script:app = Start-App $opts.ExePath @('--list')
    Log 'launched'
    Start-Sleep 5
    Open-Panels

    # Launch 1: an empty library, one search, one song, one radio.
    $empty = @{ error = ''; seen = '' }
    try {
        Press-Named 'Home' 'Hyperlink'
        # With nothing played the page says so, and that is shown only once the recommendation rows have answered.
        $null = Wait-Until { @(Get-Names 'Text') -ccontains 'Nothing to play yet' -or @(Get-Names 'Group') -ccontains 'Your playlists' } 20 'Home showed neither its empty message nor its playlists'
        Start-Sleep 3
        $empty.seen = if (@(Get-Names 'Text') -ccontains 'Nothing to play yet') { 'the empty message' } else { 'only the sample playlists' }
        $rows = @(Select-RecsRows (Get-Names 'Group'))
        if ($rows.Count) { $empty.error = "Home shows $($rows.Count) recommendation row(s) on an empty library" }
    } catch { $empty.error = $_.Exception.Message }

    $search = @{ error = '' }
    try {
        Press-Named 'Search' 'Hyperlink'
        Select-Chip 'YouTube'
        Select-Chip 'Songs'
        Start-Sleep 2
        $problem = Get-SignInProblem (Get-Names) 'YouTube Music'
        if ($problem) { throw "SKIP: $problem" }
        if (-not (Submit-Search $script:app $Query '^Add .+ to a playlist$')) {
            $problem = Get-SignInProblem (Get-Names) 'YouTube Music'
            if ($problem) { throw "SKIP: $problem" }
            throw 'the YouTube Music search showed no songs'
        }
        Start-Sleep 3
        $names = Get-ButtonNames
        Log "search done, $(@($names | Where-Object { $_ -cmatch '^Add .+ to a playlist$' }).Count) song rows shown"
        $script:songs = @(Select-Songs $names -Count 8)
        foreach ($row in 1..8) { Add-ToPlaylist $row }
        Log 'playlist of 8 songs ready'
    } catch { $search.error = $_.Exception.Message }

    Invoke-Check 5 'An empty library shows no recommendation rows and a search result plays' {
        if ($empty.error) { throw $empty.error }
        if ($search.error) { throw $search.error }
        Press-Named (PlayName 3)
        Assert-Current 3
        $took = Wait-Playing 3
        "Home showed $($empty.seen) and no recommendation row; a search result played after $(Format-Seconds $took)"
    }

    $radio = @{ error = ''; titles = @(); rows = @() }
    # Checks 2, 3 and 4 need the kept answer too, so the radio is started for them when check 1 is not asked for.
    $startRadio = {
        if ($search.error) { throw $search.error }
        # Pressed on the result row, which is still on show.
        Press-Named "Start radio from $(Title 8)"
        Assert-Current 8
        $took = Wait-Playing 8
        $seed = (Get-RecsSongs)[7].Video
        $seen = @{ rows = @() }
        try { $null = Wait-Until { $seen.rows = @(Get-RadioRows | Where-Object seed -CEQ $seed); $seen.rows.Count } 45 'radio' 1000 }
        catch { throw 'no radio answer was kept for the seed within 45 s' }
        $radio.rows = @(Get-RadioRows)
        $radio.titles = @(Get-RadioTitles $seed)
        $seen.problem = 'the queue is empty'
        try { $null = Wait-Until { $seen.problem = Get-RadioQueueProblem @(Get-Queue) $radio.titles; -not $seen.problem } 30 'queue' }
        catch { throw $seen.problem }
        if (-not (Test-PicksMarked (Get-Names 'Text'))) { throw 'the Queue panel does not say where the picks start' }
        "seed playing after $(Format-Seconds $took); $($seen.rows[0].songs) songs kept for it, $(@(Get-Queue).Count) waiting in the Queue under '$($script:PicksHeading)'"
    }
    if (Test-Selected 1 $Only) { Invoke-Check 1 'Start radio from a search result fills the Queue and plays the seed' $startRadio }
    elseif ((Test-Selected 2 $Only) -or (Test-Selected 3 $Only) -or (Test-Selected 4 $Only)) {
        try { $null = & $startRadio } catch { Log "the radio for the later checks did not start: $($_.Exception.Message)" }
    }
    if ($search.error) {
        $why = if ($search.error -like 'SKIP: *') { $search.error } else { "SKIP: not run: $($search.error)" }
        foreach ($check in @(@(2, 'Starting the same radio again uses the kept answer'), @(3, 'Autoplay continues past a short list'),
                @(4, 'Home shows the three recommendation rows and a card plays its row'), @(6, 'Next records a skip and a skipped song ranks below a liked one'))) {
            Invoke-Check $check[0] $check[1] { throw $why }
        }
        return
    }

    # Launch 2: the library seeded, then reopened.
    if ((Get-Player).Button -ceq 'Pause') { Press-Player 'Pause' }
    Wait-Quiet
    Stop-App $script:app
    $script:app = $null
    $songs = @(Get-RecsSongs)
    if ($songs.Count -lt 8) { throw "the library holds $($songs.Count) of the 8 songs" }
    $roles = Select-RecsRoles @($songs | ForEach-Object Title) $radio.titles
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    Invoke-Sql ((New-RecsSeedSql $songs $roles $now) -join "`n") exec
    foreach ($row in $roles.Liked, $roles.Artist) { $script:songs[$row - 1].Artists = $script:RecsArtist }
    Log 'throwaway library seeded'
    Start-Kept
    Open-Panels
    $seed = $songs[7].Video
    $kept = @{ ok = $radio.rows.Count -gt 0 }
    $why = 'SKIP: not run: check 1 kept no radio answer'

    $landing = @{ error = ''; recs = $null }
    try { $landing.recs = Read-HomeRecs } catch { $landing.error = $_.Exception.Message }

    Invoke-Check 4 'Home shows the three recommendation rows and a card plays its row' {
        if (-not $kept.ok) { throw $why }
        if ($landing.error) { throw $landing.error }
        $rows = @($landing.recs.Rows)
        $want = @("because:$(Title 8)", 'more', 'rediscover')
        if (-not (Test-SameList @($want | Sort-Object) @($rows | Sort-Object))) { throw "Home shows the rows '$($rows -join ' ')', expected '$($want -join ' ')'" }
        $because = @($landing.recs.Cards['because'])
        $titled = @($because | Where-Object { Find-CardTitle $_ $radio.titles })
        if ($titled.Count -ne $because.Count) { throw "$($because.Count - $titled.Count) card(s) of 'Because you played' are not songs of the kept radio" }
        if ((Find-Card @($landing.recs.Cards['rediscover']) (Title $roles.Liked)) -lt 0) { throw "'Rediscover' has no card for the liked song" }
        if ((Find-Card @($landing.recs.Cards['more']) (Title $roles.Artist)) -lt 0) { throw "'More from artists you like' has no card for the song by its artist" }
        $at = if ($because.Count -ge 3) { 1 } else { 0 }
        $title = Find-CardTitle $because[$at] $radio.titles
        Press-Named $because[$at] 'Button' (Get-Named "Because you played $(Title 8)" 'Group')
        $null = Wait-Until { (Get-Player).Title -ceq $title } 15 'current'
        Wait-PlayingTitle $title
        $seen = @{ problem = '' }
        try { $null = Wait-Until { $seen.problem = Get-FollowProblem $because $at @(Get-Queue); -not $seen.problem } 15 'queue' }
        catch { throw $seen.problem }
        Press-Player 'Pause'; Wait-Button 'Play' 'pause'
        "rows: Because you played (song 8, $($because.Count) cards), More from artists you like ($(@($landing.recs.Cards['more']).Count)), Rediscover ($(@($landing.recs.Cards['rediscover']).Count)); card $($at + 1) played and the cards after it queued"
    }
    $script:halt = $null

    Invoke-Check 2 'Starting the same radio again after a restart uses the kept answer' {
        if (-not $kept.ok) { throw $why }
        Press-Named "$Playlist, playlist" 'Hyperlink'
        $null = Get-Named (PlayName 8) 'Button'
        Press-Named "Start radio from $(Title 8)"
        Assert-Current 8
        $took = Wait-Playing 8
        $seen = @{ problem = '' }
        # No answer is stored again and none is asked for: the row keeps the expiry it got when it was kept.
        try { $null = Wait-Until { $seen.problem = Get-RadioQueueProblem @(Get-Queue) $radio.titles; -not $seen.problem } 30 'queue' }
        catch { throw $seen.problem }
        Start-Sleep 5
        $problem = Get-RadioKeptProblem $radio.rows @(Get-RadioRows) $seed
        if ($problem) { throw $problem }
        if (@(Get-Names 'Text' | Where-Object { $_ -cmatch '^No (radio from|YouTube Music radio)' }).Count) { throw 'a notice says the radio failed' }
        Press-Player 'Pause'; Wait-Button 'Play' 'pause'
        "seed playing after $(Format-Seconds $took); the queue holds songs of the kept answer; stored row and expiry unchanged, so nothing was asked"
    }
    $script:halt = $null

    Invoke-Check 6 'Next records a skip and a skipped song ranks below a liked one' {
        if ($landing.error) { throw $landing.error }
        $problem = Get-RankProblem @($landing.recs.Cards['rediscover']) (Title $roles.Liked) (Title $roles.Skippy)
        if ($problem) { throw "Rediscover: $problem" }
        $last = Get-LastHistoryId
        $row = $roles.SkipTest
        Press-Named "$Playlist, playlist" 'Hyperlink'
        $null = Get-Named (PlayName $row) 'Button'
        Press-Named (PlayName $row)
        Assert-Current $row
        $null = Wait-Playing $row
        $listened = (Get-Player).Position
        Press-Player 'Next'
        $seen = @{ play = $null; problem = '' }
        $ask = "SELECT h.id, t.title, h.end_reason, h.listened_ms FROM history h JOIN tracks t ON t.id = h.track_id WHERE h.id > $last"
        try {
            $null = Wait-Until {
                $seen.play = Select-NewPlay @(Invoke-Sql $ask query) (Title $row) $last
                $seen.problem = Get-SkipProblem $seen.play
                -not $seen.problem
            } 15 'history' 500
        } catch { throw $seen.problem }
        Press-Player 'Pause'
        "Next $(Format-Seconds ($listened / 1000)) into row ${row}: history says '$($seen.play.end_reason)' after $($seen.play.listened_ms) ms; in Rediscover the liked song comes before the skipped one (3 finished plays, 2 skips)"
    }
    $script:halt = $null

    Invoke-Check 3 'Autoplay continues past a short list and is off with repeat on' {
        $a, $b = $roles.ShortA, $roles.Seed
        Press-Named "$($script:ShortPlaylist), playlist" 'Hyperlink'
        $null = Get-Named "Remove $(Title $a) from this playlist" 'Button'
        Set-Repeat 'Repeat all'
        Press-Named (PlayName $a)
        Assert-Current $a
        $null = Wait-Playing $a
        # A refill is looked at as soon as a song sounds, so a few seconds are enough to see that none comes.
        Start-Sleep 10
        Assert-Queue @($b) 'repeat on'
        if (Test-PicksMarked (Get-Names 'Text')) { throw 'repeat is on and the Queue panel shows picks' }
        Set-Repeat 'Repeat'
        # The last song queued is the seed, whose radio the library keeps: the refill takes its picks from that, so
        # they come while the song plays and no request goes out (the pace the seed sets would stop one anyway).
        $seen = @{ queue = @() }
        try { $null = Wait-Until { $seen.queue = @(Get-Queue); $seen.queue.Count -gt 1 -and (Test-PicksMarked (Get-Names 'Text')) } 30 'picks' }
        catch { throw "repeat is off and the queue holds $($seen.queue.Count) song(s) after 30 s, without picks" }
        if ($seen.queue[0] -cne (Title $b)) { throw 'the picks came ahead of the song queued' }
        $picks = @($seen.queue | Select-Object -Skip 1)
        $inList = @($picks | Where-Object { $_ -cin (Title $a), (Title $b) })
        if ($inList.Count) { throw 'a pick is a song of the short list' }
        # Next to the last song of the list, then its end: the first pick has to play on.
        Press-Player 'Next'
        $null = Wait-Playing $b
        $first = @(Get-Queue)[0]
        Seek-NearEnd
        $null = Wait-Until { (Get-Player).Title -ceq $first } 45 'next'
        Wait-PlayingTitle $first
        $note = ''
        if ($kept.ok) {
            $problem = Get-RadioKeptProblem $radio.rows @(Get-RadioRows) $seed
            if ($problem) { throw "after the picks: $problem" }
            $note = '; no new radio answer'
        }
        Press-Player 'Pause'
        "repeat on: no picks in 10 s; off: $($picks.Count) picks under the heading, none from the list; a pick played on after the list$note"
    }
}
