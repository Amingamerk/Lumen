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

Write-Host "$script:passed passed, $script:failed failed"
if ($script:failed -gt 0) { exit 1 }
exit 0
