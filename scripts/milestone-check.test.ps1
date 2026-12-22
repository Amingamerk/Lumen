# Tests the pure helpers of milestone-check.ps1 (options, song and queue reading, media session choice, result table).
# Run: pwsh -NoProfile -File scripts/milestone-check.test.ps1
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

. (Join-Path $PSScriptRoot 'milestone-check.ps1')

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
    $e = @($Expected | ForEach-Object { [string]$_ }) -join '|'
    $a = @($Actual | ForEach-Object { [string]$_ }) -join '|'
    if ($e -cne $a) { throw "$What - expected '$e', got '$a'" }
}

function Assert-Throws([scriptblock]$Body, [string]$Pattern) {
    try { & $Body | Out-Null } catch {
        if ($_.Exception.Message -notmatch $Pattern) { throw "wrong error: $($_.Exception.Message)" }
        return
    }
    throw "expected an error matching '$Pattern'"
}

function New-Names([string[]]$Titles) {
    foreach ($t in $Titles) { "Play $t by Artist of $t"; "Add $t to the queue"; "Add $t to a playlist" }
}

Test-Case 'options default the exe and output below the repo root' {
    $root = Join-Path ([IO.Path]::GetTempPath()) ('mcheck-' + [guid]::NewGuid().ToString('N'))
    $exe = Join-Path $root 'src-tauri/target/release/lumen.exe'
    New-Item -ItemType Directory -Force (Split-Path $exe) | Out-Null
    Set-Content $exe ''
    try {
        $o = Resolve-CheckOptions -RepoRoot $root
        Assert-Equal (Resolve-Path -LiteralPath $exe).Path $o.ExePath 'exe'
        if (-not $o.OutDir.StartsWith((Join-Path $root 'src-tauri/target/milestone-check'))) { throw "out dir $($o.OutDir)" }
    } finally { Remove-Item -LiteralPath $root -Recurse -Force }
}

Test-Case 'options reject a missing exe' {
    Assert-Throws { Resolve-CheckOptions -RepoRoot ([IO.Path]::GetTempPath()) -ExePath 'nope/lumen.exe' } 'pnpm tauri build'
}

Test-Case 'songs are read with their artists, in result order' {
    $songs = @(Select-Songs @(New-Names 'One', 'Two', 'Three') -Count 2)
    Assert-Equal @('One', 'Two') @($songs.Title) 'titles'
    Assert-Equal @('Artist of One', 'Artist of Two') @($songs.Artists) 'artists'
}

Test-Case 'a title holding " by " keeps its own artists' {
    $names = @('Play Stand by Me by Ben', 'Add Stand by Me to a playlist')
    $song = @(Select-Songs $names -Count 1)[0]
    Assert-Equal 'Stand by Me' $song.Title 'title'
    Assert-Equal 'Ben' $song.Artists 'artists'
}

Test-Case 'a repeated title is taken once' {
    $names = New-Names 'One', 'one', 'Two'
    Assert-Equal @('One', 'Two') @((Select-Songs $names -Count 2).Title) 'titles'
}

Test-Case 'of two songs with one title the first one''s artists are kept' {
    $names = @('Play One by First', 'Add One to a playlist', 'Play One by Second', 'Add One to a playlist')
    $songs = @(Select-Songs $names -Count 1)
    Assert-Equal 'First' $songs[0].Artists 'artists'
}

Test-Case 'long mixes only fill up what ordinary songs leave' {
    $names = New-Names '1 hour of rain', 'One', 'Night mix', 'Two'
    Assert-Equal @('One', 'Two') @((Select-Songs $names -Count 2).Title) 'enough songs'
    Assert-Equal @('One', 'Two', '1 hour of rain') @((Select-Songs $names -Count 3).Title) 'filled up'
}

Test-Case 'a title that starts another one is not confused with it' {
    $names = @('Play One by One by Z', 'Play One by Y', 'Add One to a playlist', 'Add One by One to a playlist')
    $songs = @(Select-Songs $names -Count 2)
    Assert-Equal @('One', 'One by One') @($songs.Title) 'titles'
    Assert-Equal @('Y', 'Z') @($songs.Artists) 'artists'
}

Test-Case 'too few songs is an error' {
    Assert-Throws { Select-Songs @(New-Names 'One') -Count 2 } 'only 1 of 2'
}

Test-Case 'the queue is read from the move handles, in order' {
    $names = @('Close queue', 'Clear queue', 'Move B', 'Remove B from the queue', 'Move Move A', 'Remove Move A from the queue')
    Assert-Equal @('B', 'Move A') @(Get-QueueTitles $names) 'titles'
}

Test-Case 'an empty queue has no titles' {
    Assert-Equal 0 @(Get-QueueTitles @('Close queue')).Count 'count'
}

Test-Case 'songs autoplay added are not counted as the queue' {
    $names = 'Move A', 'Move B', 'Up next from recommendations', 'Move C'
    Assert-Equal @('A', 'B') @(Get-QueueTitles (Select-OwnQueue $names)) 'own songs'
    Assert-Equal @('A', 'B') @(Get-QueueTitles (Select-OwnQueue $names[0..1])) 'no autoplay'
    Assert-Equal 0 @(Get-QueueTitles (Select-OwnQueue $names[2..3])).Count 'only autoplay'
}

Test-Case 'a resolver is this app''s beside the exe or in the update folder' {
    Assert-Equal $true (Test-ResolverPath 'C:\app\yt-dlp\yt-dlp.exe' 'C:\app' 'C:\data') 'bundled'
    Assert-Equal $true (Test-ResolverPath 'c:\DATA\versions\1\yt-dlp.exe' 'C:\app' 'C:\data') 'updated'
    Assert-Equal $false (Test-ResolverPath 'C:\application\yt-dlp.exe' 'C:\app' 'C:\data') 'another folder with the same start'
    Assert-Equal $false (Test-ResolverPath '' 'C:\app' 'C:\data') 'no path'
    Assert-Equal $false (Test-ResolverPath '\\server\yt-dlp.exe' 'C:\app' '') 'an empty folder holds nothing'
}

Test-Case 'every stage of loading counts as loading' {
    foreach ($text in 'Loading…', 'Resolving…', 'Almost ready…', 'Buffering…') { Assert-Equal 'Loading…' (ConvertTo-Status $text) $text }
    foreach ($text in 'Reconnecting…', 'Ended', 'Could not play') { Assert-Equal $text (ConvertTo-Status $text) $text }
    Assert-Equal $null (ConvertTo-Status 'Some artist') 'other text'
}

Test-Case 'the song of a yt-dlp run is read from its command line' {
    Assert-Equal 'a-b_c1234XY' (Get-ResolvedId 'yt-dlp.exe --retries 1 -- https://music.youtube.com/watch?v=a-b_c1234XY') 'id'
    Assert-Equal $null (Get-ResolvedId '') 'no command line'
}

Test-Case 'titles are told as playlist row numbers' {
    $songs = @(Select-Songs @(New-Names 'One', 'Two', 'Three') -Count 3)
    Assert-Equal '3,1,?' (Format-Rows @('Three', 'One', 'Other') $songs) 'rows'
    Assert-Equal 'none' (Format-Rows @() $songs) 'empty'
}

Test-Case 'lists match only with the same items in the same order and case' {
    Assert-Equal True (Test-SameList @('a', 'b') @('a', 'b')) 'same'
    Assert-Equal False (Test-SameList @('a', 'b') @('b', 'a')) 'order'
    Assert-Equal False (Test-SameList @('a') @('A')) 'case'
    Assert-Equal False (Test-SameList @('a') @('a', 'a')) 'length'
    Assert-Equal True (Test-SameList @() @()) 'empty'
}

Test-Case 'media keys are sent only while the current session is Lumen' {
    Assert-Equal ok (Get-MediaKeyVerdict @('Spotify.exe', 'dev.lumen.player') 'dev.lumen.player') 'current'
    Assert-Equal other (Get-MediaKeyVerdict @('Spotify.exe', 'dev.lumen.player') 'Spotify.exe') 'another app'
    Assert-Equal none (Get-MediaKeyVerdict @('Spotify.exe') 'Spotify.exe') 'no session'
    Assert-Equal none (Get-MediaKeyVerdict @() '') 'nothing'
}

Test-Case 'a reason is one table-safe line without addresses' {
    $reason = Format-Reason "no stream`r`nfrom https://example.invalid/x?sig=abc | stop"
    Assert-Equal 'no stream from <address> / stop' $reason 'reason'
}

Test-Case 'a long reason is cut' {
    Assert-Equal 200 (Format-Reason ('x' * 500)).Length 'length'
}

Test-Case 'seconds read the same in every locale' {
    $before = [cultureinfo]::CurrentCulture
    try {
        [cultureinfo]::CurrentCulture = [cultureinfo]'da-DK'
        Assert-Equal '10.6 s' (Format-Seconds 10.64) 'seconds'
    } finally { [cultureinfo]::CurrentCulture = $before }
}

Test-Case 'the table is markdown in check order' {
    $rows = @(
        New-CheckRow 3 'Queue edits' 'FAIL' 'wrong order'
        New-CheckRow 1 'Play from a row' 'PASS' 'ok'
    )
    $lines = @(Format-CheckTable $rows)
    Assert-Equal '| # | Check | Result | Reason |' $lines[0] 'header'
    Assert-Equal '| 1 | Play from a row | PASS | ok |' $lines[2] 'first'
    Assert-Equal '| 3 | Queue edits | FAIL | wrong order |' $lines[3] 'second'
}

Test-Case 'a row takes only the three results' {
    Assert-Throws { New-CheckRow 1 'x' 'MAYBE' '' } 'MAYBE'
}

Test-Case 'the exit code is 1 only for a failure' {
    Assert-Equal 0 (Get-ExitCode @((New-CheckRow 1 a PASS x), (New-CheckRow 2 b SKIP y))) 'pass and skip'
    Assert-Equal 1 (Get-ExitCode @((New-CheckRow 1 a PASS x), (New-CheckRow 2 b FAIL y))) 'fail'
    Assert-Equal 1 (Get-ExitCode @()) 'nothing ran'
}

Test-Case 'without -Only every check is selected, with it only that one' {
    Assert-Equal True (Test-Selected 3 0) 'all'
    Assert-Equal True (Test-Selected 3 3) 'the one'
    Assert-Equal False (Test-Selected 4 3) 'another'
}

# A queue that changes as the given reads, one per send.
function Invoke-FakeMove([object[]]$AfterSend) {
    $fake = @{ sends = 0 }
    Invoke-KeyMove -Before 'a', 'b' -After 'b', 'a' -Seconds 0.3 -Send { $fake.sends++ } -Read {
        if ($fake.sends) { $AfterSend[$fake.sends - 1] } else { 'a', 'b' }
    }
}

Test-Case 'a key move that lands is sent once' {
    Assert-Equal 1 (Invoke-FakeMove @(, @('b', 'a'))) 'sends'
}

Test-Case 'a key that moved nothing is sent once more' {
    Assert-Equal 2 (Invoke-FakeMove @(@('a', 'b'), @('b', 'a'))) 'sends'
}

Test-Case 'a key that moves nothing twice fails' {
    Assert-Throws { Invoke-FakeMove @(@('a', 'b'), @('a', 'b'), @('b', 'a')) } 'moved nothing in 2 sends'
}

Test-Case 'a wrong order fails without another send' {
    Assert-Throws { Invoke-FakeMove @(@('a'), @('b', 'a')) } 'wrong order after send 1'
}

# ---- Milestone 5 ----
. (Join-Path $PSScriptRoot 'milestone-check-m5.ps1')

function New-Videos { foreach ($i in 1..4) { [pscustomobject]@{ Id = "video$i"; DurationMs = 1000 * $i; Title = "It's $i" } } }

Test-Case 'Milestone 4 has nine checks and Milestone 5 seven' {
    Assert-Throws { Test-Only -Milestone 5 -Only 8 } 'checks 1 to 7'
    Test-Only -Milestone 5 -Only 7
    Test-Only -Milestone 4 -Only 9
    Test-Only -Milestone 5 -Only 0
}

Test-Case 'the fixture holds five songs: three matched well, two doubtful, one without a match' {
    $songs = @(Get-FixtureSongs @(New-Videos))
    Assert-Equal @('Check song 1', 'Check song 2', 'Check song 3', 'Check song 4', 'Check song 5') @($songs.Title) 'titles'
    Assert-Equal @('video1', '', 'video2', 'video3', 'video4') @($songs.Video) 'videos'
    Assert-Equal @('good', 'none', 'good', 'doubtful', 'doubtful') @($songs.Match) 'matches'
}

Test-Case 'the fixture needs four videos' {
    Assert-Throws { Get-FixtureSongs @(New-Videos)[0..2] } 'needs 4'
}

Test-Case 'the seed settles every imported song, so nothing waits to be matched' {
    $sql = (New-SeedSql @(Get-FixtureSongs @(New-Videos))) -join "`n"
    Assert-Equal 5 ([regex]::Matches($sql, 'INSERT INTO spotify_likes')).Count 'liked'
    Assert-Equal 4 ([regex]::Matches($sql, 'INSERT INTO matches')).Count 'matches'
    Assert-Equal 1 ([regex]::Matches($sql, 'INSERT INTO spotify_unmatched')).Count 'unmatched'
    Assert-Equal 3 ([regex]::Matches($sql, 'INSERT INTO playlist_entries')).Count 'entries'
    if ($sql -notmatch "DELETE FROM playlists WHERE id = 'long-haul'") { throw 'the sample playlist stays' }
}

Test-Case 'text in the seed is quoted for SQL' {
    Assert-Equal "'It''s'" (Format-Sql "It's") 'quote'
    $sql = (New-SeedSql @(Get-FixtureSongs @(New-Videos))) -join "`n"
    if ($sql -notmatch "It''s 3") { throw 'the candidate title is not quoted' }
}

Test-Case 'the review buttons are told by song number' {
    $names = @('Play the match for Check song 4', 'Accept the match for Check song 4', 'Replace the match for Check song 4', 'Find a song for Check song 2', 'Search')
    Assert-Equal '2:find 4:accept,play,replace' (Format-Review $names) 'entries'
    Assert-Equal 'none' (Format-Review @('Search')) 'empty'
}

Test-Case 'one skip notice naming the unmatched song passes' {
    $lq = [char]0x201C
    $rq = [char]0x201D
    $one = "No match for ${lq}Check song 2${rq} on YouTube Music."
    Assert-Equal True (Test-OneNotice @(@(), @($one), @($one), @()) 'Check song 2') 'one'
    Assert-Equal False (Test-OneNotice @(@(), @()) 'Check song 2') 'none seen'
    Assert-Equal False (Test-OneNotice @(, @($one, $one)) 'Check song 2') 'two at once'
    Assert-Equal False (Test-OneNotice @(@($one), @("${lq}Check song 3${rq} is not matched yet.")) 'Check song 2') 'another one'
}

Test-Case 'corrections hold when 4 keeps its video and 5 got another' {
    $row = { param($Song, $Video, $Manual) [pscustomobject]@{ title = "Check song $Song"; video = $Video; manual = $Manual } }
    $songs = @(Get-FixtureSongs @(New-Videos))
    Assert-Equal '' (Get-CorrectionProblem @((& $row 4 'video3' 1), (& $row 5 'other' 1)) $songs) 'good'
    if (-not (Get-CorrectionProblem @((& $row 4 'video3' 0), (& $row 5 'other' 1)) $songs)) { throw 'not accepted' }
    if (-not (Get-CorrectionProblem @((& $row 4 'video3' 1), (& $row 5 'video4' 1)) $songs)) { throw 'not replaced' }
    if (-not (Get-CorrectionProblem @() $songs)) { throw 'missing rows' }
}

Test-Case 'Spotify sign-ins are counted from the target names alone' {
    $lines = @('    Target: LegacyGeneric:target=manifest.lumen-youtube-music', '    Type: Generic')
    Assert-Equal 0 (Measure-Targets $lines 'lumen-spotify') 'none'
    Assert-Equal 1 (Measure-Targets $lines 'lumen-youtube-music') 'control'
    $lines += '    Mål: LegacyGeneric:target=manifest.lumen-spotify', '    Target: LegacyGeneric:target=chunk-0.lumen-spotify-list', '    User: lumen-spotify'
    Assert-Equal 2 (Measure-Targets $lines 'lumen-spotify') 'both names, localized label'
}

# ---- Milestone 7 ----
. (Join-Path $PSScriptRoot 'milestone-check-m7.ps1')

Test-Case 'Milestone 7 has five checks' {
    Assert-Throws { Test-Only -Milestone 7 -Only 6 } 'checks 1 to 5'
    Test-Only -Milestone 7 -Only 5
    Test-Only -Milestone 7 -Only 0
}

Test-Case 'a service that is not connected is told from its search page' {
    if (-not (Get-SignInProblem @('Search', 'Connect SoundCloud to search it') 'SoundCloud')) { throw 'disconnected' }
    if (-not (Get-SignInProblem @('Your SoundCloud session expired') 'SoundCloud')) { throw 'expired' }
    if (-not (Get-SignInProblem @('Sign in to search YouTube Music') 'YouTube Music')) { throw 'YouTube disconnected' }
    if (-not (Get-SignInProblem @('Your session expired') 'YouTube Music')) { throw 'YouTube expired' }
    Assert-Equal '' (Get-SignInProblem @('Press Enter to search') 'SoundCloud') 'ready'
    Assert-Equal '' (Get-SignInProblem @('Connect SoundCloud to search it') 'YouTube Music') 'the other service'
}

Test-Case 'every SoundCloud row needs its badge and no other' {
    Assert-Equal '' (Get-BadgeProblem @('SC', 'x', 'SC') 2) 'good'
    if (-not (Get-BadgeProblem @('SC') 2)) { throw 'a missing badge passed' }
    if (-not (Get-BadgeProblem @('SC', 'SC', 'YT') 2)) { throw 'another badge passed' }
}

Test-Case 'the YouTube song differs from the SoundCloud one by more than case' {
    $songs = @([pscustomobject]@{ Title = 'one' }, [pscustomobject]@{ Title = 'Two' })
    Assert-Equal 'Two' (Select-OtherSong $songs 'One').Title 'other'
    Assert-Equal 0 @(Select-OtherSong @($songs[0]) 'One' | Where-Object { $_ }).Count 'none'
}

Test-Case 'skip notices are told from the reasons on greyed rows' {
    $q = [char]0x201C; $e = [char]0x201D
    $notices = @(
        "Lumen skipped 2 songs it cannot play, the last ${q}A$e."
        "SoundCloud only lets Lumen play a preview of ${q}A$e."
        "SoundCloud does not let Lumen play ${q}A$e."
        "${q}A$e is no longer on SoundCloud."
        "No match for ${q}A$e."
    )
    Assert-Equal 5 @(Select-SkipNotices $notices).Count 'notices'
    Assert-Equal 0 @(Select-SkipNotices @('No longer on SoundCloud', 'Preview only', 'Check preview song')).Count 'rows'
}

Test-Case 'the skip playlist holds the song first and last around a removed and a preview one' {
    $sql = (New-SkipSeedSql 'track-1') -join "`n"
    Assert-Equal 4 ([regex]::Matches($sql, 'INSERT INTO playlist_entries')).Count 'entries'
    Assert-Equal @('0', '3') @([regex]::Matches($sql, "(\d), 'track-1'\)") | ForEach-Object { $_.Groups[1].Value }) 'the song'
    Assert-Equal @('gone', 'preview') @([regex]::Matches($sql, "soundcloud_playability [^;]*'(\w+)'\)") | ForEach-Object { $_.Groups[1].Value }) 'reasons'
}

Test-Case 'the fallback song is imported, unmatched and still owed its SoundCloud search' {
    $song = [pscustomobject]@{ Title = "It's"; ArtistsJson = '["A"]'; DurationMs = 1234 }
    $sql = (New-FallbackSeedSql $song) -join "`n"
    Assert-Equal 1 ([regex]::Matches($sql, 'INSERT INTO spotify_unmatched \(source_id\)')).Count 'unmatched, not yet tried'
    Assert-Equal 1 ([regex]::Matches($sql, 'INSERT INTO spotify_likes')).Count 'liked'
    if ($sql -notmatch "'It''s', '\[""A""\]', 1234") { throw 'the song is not copied' }
}

Test-Case 'the fallback search is read from the library rows' {
    $row = { param($Tried, $Failures, $Matched) [pscustomobject]@{ tried = $Tried; failures = $Failures; matched = $Matched } }
    Assert-Equal '' (Get-FallbackState (& $row 0 0 $null)) 'waiting'
    Assert-Equal 'matched' (Get-FallbackState (& $row $null $null 'soundcloud')) 'matched'
    Assert-Equal 'none' (Get-FallbackState (& $row 1 0 $null)) 'nothing found'
    Assert-Equal 'failed' (Get-FallbackState (& $row 0 1 $null)) 'bad reply'
}

# ---- Milestone 9 ----
. (Join-Path $PSScriptRoot 'spotify-check.ps1')
. (Join-Path $PSScriptRoot 'milestone-check-m9.ps1')

Test-Case 'Milestone 9 has eight checks' {
    Assert-Throws { Test-Only -Milestone 9 -Only 9 } 'checks 1 to 8'
    Test-Only -Milestone 9 -Only 8
    Test-Only -Milestone 9 -Only 0
}

Test-Case 'the seeded Spotify songs have track ids the web player takes' {
    $songs = @(Get-SpotifySongs)
    Assert-Equal 2 $songs.Count 'songs'
    foreach ($s in $songs) { if ($s.SpotifyId -cnotmatch '^[0-9A-Za-z]{22}$') { throw "id $($s.SpotifyId)" } }
}

Test-Case 'the seeded Spotify songs carry the titles the web player shows for them' {
    # The app counts a song as started only under the title the library holds.
    $titles = @(Get-SpotifySongs | ForEach-Object Title)
    Assert-Equal 'Never Gonna Give You Up - 2022 Remaster' $titles[0] 'first'
    Assert-Equal 'Mr. Brightside' $titles[1] 'second'
}

Test-Case 'the Spotify seed matches only the first song and leaves nothing to match' {
    $match = [pscustomobject]@{ Id = 'video1'; Title = "It's"; DurationMs = 1000 }
    $sql = (New-SpotifySeedSql $match 'track-y') -join "`n"
    Assert-Equal 1 ([regex]::Matches($sql, 'INSERT INTO matches')).Count 'matched'
    Assert-Equal 1 ([regex]::Matches($sql, 'INSERT INTO spotify_unmatched \(source_id, soundcloud_tried\) VALUES \(''3n3Ppam7vgaVa1iaRUc9Lp'', 1\)')).Count 'the second, searched for'
    Assert-Equal 3 ([regex]::Matches($sql, 'INSERT INTO playlist_entries')).Count 'entries'
    if ($sql -notmatch "2, 'track-y'\)") { throw 'the other song is not third' }
    if ($sql -notmatch "'It''s'") { throw 'the match title is not quoted' }
    if ($sql -match 'spotify_import|spotify_likes') { throw 'the seed pretends to be an import' }
}

Test-Case 'without a match or another song both Spotify songs are settled' {
    $sql = (New-SpotifySeedSql $null '') -join "`n"
    Assert-Equal 0 ([regex]::Matches($sql, 'INSERT INTO matches')).Count 'matched'
    Assert-Equal 2 ([regex]::Matches($sql, 'INSERT INTO spotify_unmatched')).Count 'unmatched'
    Assert-Equal 2 ([regex]::Matches($sql, 'INSERT INTO playlist_entries')).Count 'entries'
}

Test-Case 'the gate history is carried over only when there is one' {
    Assert-Equal 0 @(New-GateRestoreSql '').Count 'none'
    if ((New-GateRestoreSql '{"starts":[1]}') -notmatch 'spotify_gate .*''\{"starts":\[1\]\}''') { throw 'not restored' }
}

Test-Case 'the playback account needs its --list credential and its profile' {
    $dir = [IO.Path]::GetTempPath()
    $line = '    Target: LegacyGeneric:target=sp_dc.lumen-spotify-playback-list'
    Assert-Equal True (Test-PlaybackAccount @($line) $dir) 'both'
    Assert-Equal False (Test-PlaybackAccount @($line) (Join-Path $dir ([guid]::NewGuid()))) 'no profile'
    Assert-Equal False (Test-PlaybackAccount @() $dir) 'no credential'
    $others = 'target=sp_dc.lumen-spotify-playback', 'target=manifest.lumen-spotify-list'
    Assert-Equal False (Test-PlaybackAccount $others $dir) "the user's and the import's"
}

function New-History([long[]]$Starts = @(), [long[]]$Licences = @(), $Cooldown = $null, [bool]$Login = $false) {
    @{ starts = $Starts; licences = $Licences; cooldown_until = $Cooldown; needs_login = $Login } | ConvertTo-Json -Compress
}

Test-Case 'back-to-back starts need no spacing wait' {
    Assert-Equal 0 (Get-GateWait '' 10000) 'no history'
    Assert-Equal 0 (Get-GateWait (New-History -Starts 9970) 10000) '30 s ago'
    Assert-Equal 0 (Get-GateWait (New-History -Starts 10000) 10000) '0 s ago'
}

Test-Case 'the checks cap their own starts and licences of the last 30 minutes' {
    $seven = New-History -Starts 8300, 8500, 8700, 8900, 9100, 9300, 9500
    Assert-Equal 101 (Get-GateWait $seven 10000) 'seven starts'
    $eight = New-History -Licences 8400, 8500, 8700, 8900, 9100, 9300, 9500, 9600
    Assert-Equal 201 (Get-GateWait $eight 10000) 'eight licences'
    Assert-Equal 0 (Get-GateWait (New-History -Licences 8400, 8500) 10000) 'two licences'
}

Test-Case 'a stopped gate allows nothing' {
    Assert-Equal -1 (Get-GateWait (New-History -Login $true) 10000) 'sign-in'
    Assert-Equal -1 (Get-GateWait (New-History -Cooldown 10001) 10000) 'cool-down'
    Assert-Equal 0 (Get-GateWait (New-History -Cooldown 9999) 10000) 'over'
    Assert-Throws { Wait-GateTurn (New-History -Login $true) } 'SKIP: .*stopped'
}

Test-Case 'a far-off turn skips instead of waiting' {
    $now = Get-UnixNow
    Assert-Throws { Wait-GateTurn (New-History -Starts @($now, $now, $now, $now, $now, $now, $now)) -LongestSeconds 5 } "SKIP: the checks' own Spotify cap allows the next start"
}

Test-Case 'the counted starts are at least one and at most three' {
    Assert-Equal '' (Get-StartProblem (New-History -Starts 100, 1000, 1005) 1000) 'good'
    if (-not (Get-StartProblem (New-History -Starts 100) 1000)) { throw 'none counted' }
    if (-not (Get-StartProblem (New-History -Starts 1000, 1010, 1020, 1030) 1000)) { throw 'four' }
}

Test-Case 'the player window is found by its title, hidden or not' {
    $tops = '1|Tauri Window|True|Lumen', '2|Tauri Window|False|Lumen: Spotify player'
    $found = @(Select-SpotifyWindows $tops)
    Assert-Equal '2' $found[0].Handle 'handle'
    Assert-Equal False $found[0].Visible 'hidden'
    Assert-Equal 0 @(Select-SpotifyWindows @($tops[0])).Count 'none'
}

Test-Case 'the service is read from the player bar' {
    Assert-Equal 'Spotify' (Select-Service @('0:12', 'From Spotify')) 'spotify'
    Assert-Equal 'YouTube Music' (Select-Service @("From YouTube$([char]0x00A0)Music")) 'youtube'
    Assert-Equal '' (Select-Service @('From the album', 'Loading')) 'none'
}

Test-Case 'with more than one source the service is read from the pressed pill' {
    Assert-Equal 'Spotify' (Select-Service @('0:12') @('Shuffle', 'Play from Spotify')) 'spotify'
    Assert-Equal 'YouTube Music' (Select-Service @() @("Play from YouTube$([char]0x00A0)Music")) 'youtube'
    Assert-Equal '' (Select-Service @('0:12') @('Shuffle')) 'none pressed'
}

Test-Case 'the first Spotify song is started from its Spotify badge' {
    # A matched song plays its match from anywhere else on its row.
    $made = @{ pressed = $null }
    function Title([int]$Row) { "Song $Row" }
    function Get-Player { }
    function Open-SpotifyPlaylist { }
    function Use-SpotifyStart { }
    function Press-Named([string]$Name) { $made.pressed = $Name }
    function Assert-Current { }
    function Wait-From { 1.0 }
    $script:spotifyHalt = ''
    $null = Confirm-FirstSong
    Assert-Equal 'Play Song 1 on Spotify' $made.pressed 'button'
}

Test-Case '#176 is told from the commit messages' {
    Assert-Equal True (Test-LogHas176 "feat: x (#190)`n`nCloses #176`n") 'there'
    Assert-Equal False (Test-LogHas176 "Closes #1760`nfeat: needs #176 later") 'not there'
}

Test-Case '#176 is told from its squash commit, which names no issue' {
    Assert-Equal True (Test-LogHas176 "feat: control a spotify song in the web player from lumen's queue (#193)`n`n* fix: x") 'subject'
    Assert-Equal False (Test-LogHas176 "docs: how to control a spotify song in the web player") 'another commit'
}

Test-Case 'the milestone 9 setup searches YouTube only' {
    # SoundCloud songs would join the result of a run that is connected to it.
    $made = @{ source = $null }
    function Restore-PlaybackProfile { }
    function Get-PlaybackConnected { $false }
    function Read-GateHistory { '' }
    function Start-App { }
    function Log { }
    function Start-Sleep { }
    function Initialize-Playlist([int]$Count, [string]$Source) { $made.source = $Source; throw 'far enough' }
    $opts = [pscustomobject]@{ ExePath = 'x' }
    Assert-Throws { Invoke-Milestone9 } 'far enough'
    Assert-Equal 'YouTube' $made.source 'source'
}

Test-Case 'a failure is a skip only in a build without #176' {
    Assert-Equal 'broke' (Get-176Failure 'broke' $true) 'with'
    Assert-Equal 'SKIP: this build lacks #176: broke' (Get-176Failure 'broke' $false) 'without'
    Assert-Equal 'SKIP: stopped' (Get-176Failure 'SKIP: stopped' $false) 'already a skip'
}

Test-Case 'the seek goes well ahead of where the song is' {
    Assert-Equal 60000 (Get-SeekTarget 12000) 'early'
    Assert-Equal 80000 (Get-SeekTarget 50000) 'later'
}

# Runs -Script in a pwsh of its own, with the check scripts dot-sourced, and kills it after -Seconds: a check that
# calls itself would otherwise hold the test run for minutes before it overflows. Returns its output lines.
function Invoke-Bounded([string]$Script, [double]$Seconds = 20) {
    $load = @('milestone-check.ps1', 'milestone-check-m9.ps1' | ForEach-Object { ". '$(Join-Path $PSScriptRoot $_)'" }) -join "`n"
    $file = Join-Path ([IO.Path]::GetTempPath()) "milestone-check-test-$PID.ps1"
    [IO.File]::WriteAllText($file, "`$ErrorActionPreference = 'Stop'`n$load`n$Script", [Text.UTF8Encoding]::new($false))
    try {
        $info = [Diagnostics.ProcessStartInfo]::new((Get-Process -Id $PID).Path)
        $info.Arguments = "-NoProfile -NonInteractive -File `"$file`""
        $info.UseShellExecute = $false
        $info.RedirectStandardOutput = $true
        $info.RedirectStandardError = $true
        $p = [Diagnostics.Process]::Start($info)
        $out = $p.StandardOutput.ReadToEndAsync()
        $err = $p.StandardError.ReadToEndAsync()
        if (-not $p.WaitForExit([int]($Seconds * 1000))) { $p.Kill($true); throw "still running after $Seconds s" }
        $p.WaitForExit()
        if ($p.ExitCode) { throw "exit code $($p.ExitCode): $($err.Result)" }
        @($out.Result -split "`r?`n" | Where-Object { $_ })
    } finally { Remove-Item -LiteralPath $file -ErrorAction SilentlyContinue }
}

Test-Case 'a Spotify check runs its body once and reports it' {
    $out = Invoke-Bounded @'
$Only = 0
$script:halt = $null
$seen = [Collections.Generic.List[string]]::new()
function Add-Row($Row) { $seen.Add("$($Row.Number) $($Row.Result) $($Row.Reason)") }
$runs = @{ n = 0 }
$script:spotifySkip = ''
$script:has176 = $true
Invoke-SpotifyCheck 1 'plays' { $runs.n++; 'ran' }
Invoke-SpotifyCheck 2 'fails' -Needs176 { $runs.n++; throw 'broke' }
$script:has176 = $false
Invoke-SpotifyCheck 3 'lacks 176' -Needs176 { $runs.n++; throw 'broke' }
Invoke-SpotifyCheck 4 'fails anyway' { $runs.n++; throw 'broke' }
$script:spotifySkip = 'no account'
Invoke-SpotifyCheck 5 'no account' { $runs.n++; 'ran' }
"runs $($runs.n)"
$seen
'@
    Assert-Equal @('runs 4', '1 PASS ran', '2 FAIL broke', '3 SKIP this build lacks #176: broke', '4 FAIL broke', '5 SKIP no account') $out 'rows'
}

# ---- Milestone 6 ----
. (Join-Path $PSScriptRoot 'milestone-check-m6.ps1')

function New-RecsSongs { foreach ($i in 1..8) { [pscustomobject]@{ Id = "00000000-0000-4000-8000-00000000010$i"; Title = "Song $i"; Video = "video$i"; DurationMs = 100000 * $i } } }

Test-Case 'Milestone 6 has six checks' {
    Assert-Throws { Test-Only -Milestone 6 -Only 7 } 'checks 1 to 6'
    Test-Only -Milestone 6 -Only 6
    Test-Only -Milestone 6 -Only 0
}

Test-Case 'roles keep clear of the seed, the song played first and the songs the radio holds' {
    $titles = 1..8 | ForEach-Object { "Song $_" }
    $roles = Select-RecsRoles $titles @('Song 1', 'Song 5')
    Assert-Equal 8 $roles.Seed 'seed'
    Assert-Equal 3 $roles.Played 'played'
    Assert-Equal @(2, 4, 6) @($roles.Liked, $roles.Artist, $roles.Skippy) 'the three that carry signals'
    Assert-Equal 1 $roles.ShortA 'short list'
    Assert-Equal 3 $roles.SkipTest 'skip test'
}

Test-Case 'without enough songs outside the radio the checks are skipped' {
    $titles = 1..8 | ForEach-Object { "Song $_" }
    Assert-Throws { Select-RecsRoles $titles @('song 1', 'Song 2', 'Song 4', 'Song 5') } 'SKIP: .*radio'
    Assert-Throws { Select-RecsRoles @('a', 'b') @() } 'needs 8'
}

Test-Case 'the seed gives a liked song and a song by the same artist, a skipped song and a short list ending with the seed' {
    $songs = @(New-RecsSongs)
    $roles = Select-RecsRoles @($songs.Title) @()
    $sql = (New-RecsSeedSql $songs $roles 10000000000000) -join "`n"
    Assert-Equal 1 ([regex]::Matches($sql, 'UPDATE tracks SET artists')).Count 'artists'
    if ($sql -notmatch "WHERE id IN \('$($songs[0].Id)', '$($songs[1].Id)'\)") { throw 'the liked song and the one by its artist are not the ones set' }
    Assert-Equal 1 ([regex]::Matches($sql, 'INSERT INTO likes')).Count 'likes'
    Assert-Equal 6 ([regex]::Matches($sql, 'INSERT INTO history')).Count 'plays: one of the seed, three finished and two skipped'
    Assert-Equal 2 ([regex]::Matches($sql, "'skipped'\)")).Count 'skips'
    Assert-Equal 2 ([regex]::Matches($sql, 'INSERT INTO playlist_entries')).Count 'entries'
    if ($sql -notmatch "'Short list'") { throw 'no short list' }
    if ($sql -notmatch "VALUES \('00000000-0000-4000-8000-0000000000fd', 1, '$($songs[7].Id)'\)") { throw 'the short list does not end with the seed' }
}

Test-Case 'every play of the rediscover songs is older than the 30 days a song rests' {
    $songs = @(New-RecsSongs)
    $roles = Select-RecsRoles @($songs.Title) @()
    $now = 10000000000000
    $sql = (New-RecsSeedSql $songs $roles $now) -join "`n"
    $skippy = $songs[$roles.Skippy - 1].Id
    $starts = @([regex]::Matches($sql, "INSERT INTO history \(track_id, started_at, listened_ms, end_reason\) VALUES \('$skippy', (\d+),") | ForEach-Object { [long]$_.Groups[1].Value })
    Assert-Equal 5 $starts.Count 'plays of the skipped song'
    foreach ($at in $starts) { if ($now - $at -lt 31 * 86400000) { throw "a play is only $([int](($now - $at) / 3600000)) h old" } }
    $seed = $songs[$roles.Seed - 1].Id
    if ($sql -notmatch "VALUES \('$seed', $($now - 7200000), 800000, 'finished'\)") { throw 'the seed has no finished play two hours ago' }
}

Test-Case 'a refill that sends requests is paced out for the whole run' {
    $songs = @(New-RecsSongs)
    $sql = (New-RecsSeedSql $songs (Select-RecsRoles @($songs.Title) @()) 10000000000000) -join "`n"
    if ($sql -notmatch "INSERT OR REPLACE INTO settings \(key, value\) VALUES \('radio_refill_at', '10000000540000'\)") { throw 'the pace is not taken' }
}

Test-Case 'text in the seed is quoted' {
    $songs = @(New-RecsSongs)
    $songs[7].Id = "x'y"
    $sql = (New-RecsSeedSql $songs (Select-RecsRoles @($songs.Title) @()) 10000000000000) -join "`n"
    if ($sql -notmatch "'x''y'") { throw 'the id is not quoted' }
}

Test-Case 'the rows of Home are told from the group names' {
    $names = @('Recently played', 'Because you played Night Drive', 'More from artists you like', 'Your playlists')
    Assert-Equal @('because:Night Drive', 'more') @(Select-RecsRows $names) 'two rows'
    Assert-Equal @() @(Select-RecsRows @('Recently played', 'Liked songs')) 'none'
    Assert-Equal @('rediscover') @(Select-RecsRows @('Rediscover')) 'one'
}

Test-Case 'the longest title that starts a card is its title' {
    $titles = @('One', 'One, Two', 'Other')
    Assert-Equal 'One, Two' (Find-CardTitle 'Play One, Two, Ada' $titles) 'longest'
    Assert-Equal 'One' (Find-CardTitle 'Play One, Ada' $titles) 'plain'
    Assert-Equal $null (Find-CardTitle 'Play Three, Ada' $titles) 'none'
}

Test-Case 'a card is found by its title, whatever the artists' {
    $cards = @('Play One, Ada', 'Play One More, Ada, Bo', 'Play Two, Bo')
    Assert-Equal 1 (Find-Card $cards 'One More') 'longer title'
    Assert-Equal 0 (Find-Card $cards 'One') 'shorter title'
    Assert-Equal -1 (Find-Card $cards 'Three') 'absent'
}

Test-Case 'a liked song ranks above a song that was skipped' {
    $cards = @('Play Liked, Ada', 'Play Often, Bo', 'Play Skipped, Cy')
    Assert-Equal '' (Get-RankProblem $cards 'Liked' 'Skipped') 'right'
    if (-not (Get-RankProblem @($cards[2], $cards[0]) 'Liked' 'Skipped')) { throw 'wrong order passes' }
    if (-not (Get-RankProblem @($cards[0]) 'Liked' 'Skipped')) { throw 'the skipped one is missing' }
    if (-not (Get-RankProblem @($cards[2]) 'Liked' 'Skipped')) { throw 'the liked one is missing' }
}

Test-Case 'the queue after a card holds the cards that follow it' {
    $cards = @('Play A, x', 'Play B, x', 'Play C, x', 'Play D, x')
    Assert-Equal '' (Get-FollowProblem $cards 1 @('C', 'D')) 'exact'
    Assert-Equal '' (Get-FollowProblem $cards 1 @('C', 'D', 'Pick')) 'picks after the cards'
    Assert-Equal '' (Get-FollowProblem $cards 3 @('Pick')) 'last card'
    if (-not (Get-FollowProblem $cards 1 @('D', 'C'))) { throw 'order' }
    if (-not (Get-FollowProblem $cards 0 @('B'))) { throw 'short' }
}

$script:radioRow = { param($Seed, $Expires, $Songs = 12) [pscustomobject]@{ seed = $Seed; expires_at = $Expires; songs = $Songs } }

Test-Case 'a kept radio is unchanged when its row is the same' {
    $before = @(& $radioRow 'video8' 1000)
    Assert-Equal '' (Get-RadioKeptProblem $before @(& $radioRow 'video8' 1000) 'video8') 'same'
    if (-not (Get-RadioKeptProblem $before @(& $radioRow 'video8' 2000) 'video8')) { throw 'asked again' }
    if (-not (Get-RadioKeptProblem $before @($before[0], (& $radioRow 'video9' 1000)) 'video8')) { throw 'another radio' }
    if (-not (Get-RadioKeptProblem @() @() 'video8')) { throw 'nothing kept' }
    if (-not (Get-RadioKeptProblem $before @() 'video8')) { throw 'dropped' }
}

Test-Case 'a radio queue holds songs of the kept answer' {
    Assert-Equal '' (Get-RadioQueueProblem @('Other', 'Kept 1') @('Kept 1', 'Kept 2')) 'one of them'
    if (-not (Get-RadioQueueProblem @() @('Kept 1'))) { throw 'empty queue' }
    if (-not (Get-RadioQueueProblem @('Other') @('Kept 1'))) { throw 'none of the answer' }
    if (-not (Get-RadioQueueProblem @('Kept 1') @())) { throw 'an empty answer proves nothing' }
}

Test-Case 'a skip is a skipped play under 30 s' {
    $play = { param($End, $Ms) [pscustomobject]@{ end_reason = $End; listened_ms = $Ms } }
    Assert-Equal '' (Get-SkipProblem (& $play 'skipped' 4200)) 'skip'
    if (-not (Get-SkipProblem $null)) { throw 'no play' }
    if (-not (Get-SkipProblem (& $play 'replaced' 4200))) { throw 'replaced' }
    if (-not (Get-SkipProblem (& $play 'skipped' 30000))) { throw 'too long' }
    if (-not (Get-SkipProblem (& $play 'skipped' 0))) { throw 'nothing listened' }
    if (-not (Get-SkipProblem (& $play $null 4200))) { throw 'still open' }
}

Test-Case 'the picks are marked by their heading' {
    Assert-Equal True (Test-PicksMarked @('Queue', 'Up next from recommendations')) 'marked'
    Assert-Equal False (Test-PicksMarked @('Queue', 'Back to your queue')) 'not marked'
}

Test-Case 'a play row is read from the history rows after an id' {
    $rows = @([pscustomobject]@{ id = 5; title = 'Song 5'; end_reason = 'replaced'; listened_ms = 90000 }, [pscustomobject]@{ id = 9; title = 'Song 5'; end_reason = 'skipped'; listened_ms = 3000 })
    Assert-Equal 9 (Select-NewPlay $rows 'Song 5' 5).id 'newer'
    Assert-Equal $null (Select-NewPlay $rows 'Song 5' 9) 'none newer'
    Assert-Equal $null (Select-NewPlay $rows 'Song 6' 0) 'other title'
}

Write-Host "$script:passed passed, $script:failed failed"
if ($script:failed -gt 0) { exit 1 }
exit 0
