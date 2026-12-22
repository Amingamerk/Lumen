<#
.SYNOPSIS
Drives the release lumen.exe through a milestone's acceptance checks and prints a pass/fail table.

.DESCRIPTION
Milestone 4 (the default): starts the app with --list (a throwaway library, so the user's own library is never touched), sends one
search, puts the first 8 songs into a new playlist and checks the queue, playback, media keys, the Windows
media session and Home on it. Needs a signed-in YouTube Music account and an interactive desktop: leave the
window and the keyboard alone while it runs. Playback is muted. Check 5 reads a song's id from that library
(milestone-check-db.mjs, needs Node 24).

Requests are paced: one search (Enter is sent at most twice, only if no result showed), streams for at most
those 8 songs, no retries. A song that cannot be played stops the remaining checks.

The media key check presses the real media keys, so it is skipped while another app holds the current Windows
media session. It minimizes Lumen and puts a small window of its own in front.
Close lumen.exe first; the script refuses to start while one is running.

Milestone 5 (-Milestone 5, the checks are in milestone-check-m5.ps1): one search for 4 songs on a --list library,
which is then filled with imported Spotify songs (milestone-check-db.mjs, needs Node 24) and reopened with
--keep-list. It sends no Spotify request, one more search for a replacement, and resolves streams for at most those
4 songs.

Milestone 7 (-Milestone 7, the checks are in milestone-check-m7.ps1): SoundCloud on a --list library, which keeps a
SoundCloud sign-in of its own: connect it once by hand in a lumen.exe --list run, else the checks are skipped. One
SoundCloud search, one YouTube Music search and one search by matching, and streams for at most 3 songs. It reopens
the library with --keep-list after adding rows (milestone-check-db.mjs, needs Node 24). Playback is muted.

Milestone 9 (-Milestone 9, the checks are in milestone-check-m9.ps1): Spotify songs in Spotify's web player on a
--list library, which keeps a playback account of its own: connect it once by hand in a lumen.exe --list run, else
the checks that need it are skipped. One YouTube Music search, at most 3 Spotify starts, each within the checks' own
cap (the app limits none; the script may wait a few minutes for its turn) and while the app's safety gate has not
stopped playback, and two YouTube Music streams. No import or library is read. The check without the account renames the --list playback profile folder and renames it back. Needs Node 24.
Playback is muted.

Milestone 6 (-Milestone 6, the checks are in milestone-check-m6.ps1): Recommendations on a --list library with the
user's YouTube Music sign-in; without it every check is skipped, and SoundCloud and Spotify are not used. One YouTube
Music search and at most one radio request (Start radio from a search result); everything after reads the library: it
is filled through milestone-check-db.mjs (needs Node 24) with likes, plays and a short playlist, and reopened with
--keep-list. Refills that send requests are paced out for the run, and the radio's stored answer lets a second start
and autoplay send none. Streams are resolved only for the songs that play and the next one or two the app resolves
ahead (about a dozen). Playback is muted.

Exit code 0 when no check failed, else 1.

.PARAMETER ExePath
Release exe. Default: src-tauri/target/release/lumen.exe under the repo root.

.PARAMETER OutDir
Where log.txt and summary.md go. Default: src-tauri/target/milestone-check/<timestamp>.

.PARAMETER Query
Search text. Default 'lofi hip hop'.

.PARAMETER Only
Run just this check (1 to 9, 1 to 7 for Milestone 5, 1 to 6 for Milestone 6, 1 to 5 for Milestone 7, 1 to 8 for
Milestone 9), after the same setup.
Default 0: all of them.

.PARAMETER Milestone
4 (default), 5, 6, 7 or 9.

.EXAMPLE
pwsh -File scripts/milestone-check.ps1

.EXAMPLE
pwsh -File scripts/milestone-check.ps1 -Only 3

.EXAMPLE
pwsh -File scripts/milestone-check.ps1 -Milestone 5

.EXAMPLE
pwsh -File scripts/milestone-check.ps1 -Milestone 6

.EXAMPLE
pwsh -File scripts/milestone-check.ps1 -Milestone 7

.EXAMPLE
pwsh -File scripts/milestone-check.ps1 -Milestone 9
#>
[CmdletBinding()]
param(
    [string]$ExePath,
    [string]$OutDir,
    [string]$Query = 'lofi hip hop',
    [ValidateRange(0, 9)][int]$Only = 0,
    [ValidateSet(4, 5, 6, 7, 9)][int]$Milestone = 4
)

function Resolve-CheckOptions([string]$RepoRoot, [string]$ExePath, [string]$OutDir) {
    if (-not $ExePath) { $ExePath = Join-Path $RepoRoot 'src-tauri/target/release/lumen.exe' }
    if (-not (Test-Path -LiteralPath $ExePath)) { throw "release exe not found: $ExePath. Build it with: pnpm tauri build --no-bundle" }
    if (-not $OutDir) { $OutDir = Join-Path $RepoRoot ('src-tauri/target/milestone-check/' + (Get-Date -Format 'yyyyMMdd-HHmmss')) }
    [pscustomobject]@{ ExePath = (Resolve-Path -LiteralPath $ExePath).Path; OutDir = $OutDir }
}

# -Count songs of a result list, read from its button names. Titles differ, so each button of a song can be found
# by its exact name later. Ordinary songs come first; long mixes only fill up what they leave.
function Select-Songs([string[]]$Names, [int]$Count) {
    $titles = @(foreach ($n in $Names) { if ($n -cmatch '^Add (.+) to a playlist$') { $Matches[1] } })
    $plays = [Collections.Generic.List[string]]::new()
    foreach ($n in $Names) { if ($n -cmatch '^Play .+ by ') { $plays.Add($n) } }
    $artists = [Collections.Generic.Dictionary[string, string]]::new()
    # The longest title takes its button first, so "One" cannot take the button of "One by One".
    foreach ($t in @($titles | Sort-Object Length -Descending)) {
        $prefix = "Play $t by "
        for ($i = 0; $i -lt $plays.Count; $i++) {
            if ($plays[$i].StartsWith($prefix, [StringComparison]::Ordinal)) {
                # Of songs with one title the first is taken: its button is the one found by name.
                if (-not $artists.ContainsKey($t)) { $artists[$t] = $plays[$i].Substring($prefix.Length) }
                $plays.RemoveAt($i)
                break
            }
        }
    }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $songs = @(foreach ($t in $titles) {
            if (-not $artists.ContainsKey($t) -or -not $seen.Add($t)) { continue }
            [pscustomobject]@{ Title = $t; Artists = $artists[$t]; Long = $t -match '(?i)\b(hours?|loop|mix|session)\b' }
        })
    if ($songs.Count -lt $Count) { throw "only $($songs.Count) of $Count usable songs in the results" }
    $songs = @($songs | Where-Object { -not $_.Long }) + @($songs | Where-Object Long)
    $songs[0..($Count - 1)]
}

# The titles waiting in the queue panel, in order, from its drag handles.
function Get-QueueTitles([string[]]$ButtonNames) {
    foreach ($n in $ButtonNames) { if ($n -cmatch '^Move (.+)$') { $Matches[1] } }
}

$AutoplayHeading = 'Up next from recommendations'

# The names in the queue panel up to the songs autoplay added, which differ from run to run.
function Select-OwnQueue([string[]]$Names) {
    foreach ($n in $Names) { if ($n -ceq $AutoplayHeading) { return }; $n }
}

# Whether a yt-dlp process is this app's: the one beside the exe, or the updated one in the app's update folder.
function Test-ResolverPath([string]$Path, [string]$ExeDir, [string]$UpdateDir) {
    if (-not $Path) { return $false }
    foreach ($dir in $ExeDir, $UpdateDir) { if ($dir -and $Path.StartsWith($dir.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) { return $true } }
    $false
}

# What the player bar's words say about the song, or nothing for any other text. A loading song names its stage.
function ConvertTo-Status([string]$Text) {
    if ($Text -cin 'Loading…', 'Resolving…', 'Almost ready…', 'Buffering…') { 'Loading…' }
    elseif ($Text -cin 'Reconnecting…', 'Ended', 'Could not play') { $Text }
}

# The YouTube id a yt-dlp run was started for, or nothing.
function Get-ResolvedId([string]$CommandLine) { if ($CommandLine -cmatch 'watch\?v=([\w-]{11})\b') { $Matches[1] } }

# Titles as playlist row numbers, so no song name has to be printed.
function Format-Rows([string[]]$Titles, [object[]]$Songs) {
    $rows = @(foreach ($t in $Titles) {
            $row = '?'
            for ($i = 0; $i -lt $Songs.Count; $i++) { if ($Songs[$i].Title -ceq $t) { $row = $i + 1; break } }
            $row
        })
    if ($rows.Count) { $rows -join ',' } else { 'none' }
}

function Test-SameList([string[]]$Expected, [string[]]$Actual) {
    $e = @($Expected); $a = @($Actual)
    if ($e.Count -ne $a.Count) { return $false }
    for ($i = 0; $i -lt $e.Count; $i++) { if ($e[$i] -cne $a[$i]) { return $false } }
    $true
}

function Test-Selected([int]$Number, [int]$Only) { -not $Only -or $Number -eq $Only }

function Test-Only([int]$Milestone, [int]$Only) {
    if ($Milestone -eq 5 -and $Only -gt 7) { throw 'Milestone 5 has checks 1 to 7' }
    if ($Milestone -eq 6 -and $Only -gt 6) { throw 'Milestone 6 has checks 1 to 6' }
    if ($Milestone -eq 7 -and $Only -gt 5) { throw 'Milestone 7 has checks 1 to 5' }
    if ($Milestone -eq 9 -and $Only -gt 8) { throw 'Milestone 9 has checks 1 to 8' }
}

# Runs -Send, which presses a key that should turn the list -Before into -After, and watches -Read for it. A posted
# key can be lost, so one that changed nothing is sent once more. Returns how many sends it took.
function Invoke-KeyMove([string[]]$Before, [string[]]$After, [scriptblock]$Send, [scriptblock]$Read, [double]$Seconds = 10) {
    foreach ($attempt in 1..2) {
        & $Send
        $clock = [Diagnostics.Stopwatch]::StartNew()
        do {
            $list = @(& $Read)
            if (Test-SameList $After $list) { return $attempt }
            Start-Sleep -Milliseconds 100
        } while ($clock.Elapsed.TotalSeconds -lt $Seconds)
        if (-not (Test-SameList $Before $list)) { throw "wrong order after send $attempt" }
    }
    throw 'the key moved nothing in 2 sends'
}

# Whether a media key would reach Lumen: 'ok', 'other' (another app is current) or 'none' (no Lumen session).
function Get-MediaKeyVerdict([string[]]$Apps, [string]$Current) {
    if (-not @($Apps | Where-Object { $_ -match 'lumen' }).Count) { return 'none' }
    if ($Current -match 'lumen') { 'ok' } else { 'other' }
}

function Format-Seconds([double]$Seconds) { [string]::Format([cultureinfo]::InvariantCulture, '{0:0.0} s', $Seconds) }

# One table-safe line, without any address a message might carry.
function Format-Reason([string]$Text) {
    $line = ($Text -replace '(?i)\b[a-z][a-z0-9+.-]*://\S+', '<address>' -replace '\s+', ' ' -replace '\|', '/').Trim()
    if ($line.Length -gt 200) { $line.Substring(0, 200) } else { $line }
}

function New-CheckRow([int]$Number, [string]$Name, [ValidateSet('PASS', 'FAIL', 'SKIP')][string]$Result, [string]$Reason) {
    [pscustomobject]@{ Number = $Number; Name = $Name; Result = $Result; Reason = Format-Reason $Reason }
}

function Format-CheckTable([object[]]$Rows) {
    '| # | Check | Result | Reason |'
    '|---|---|---|---|'
    foreach ($r in @($Rows | Sort-Object Number)) { "| $($r.Number) | $($r.Name) | $($r.Result) | $($r.Reason) |" }
}

# A run that checked nothing is a failure too.
function Get-ExitCode([object[]]$Rows) {
    if (-not $Rows -or @($Rows | Where-Object Result -EQ 'FAIL').Count) { 1 } else { 0 }
}

# Runs one check and adds its row through Add-Row (the driver's, or a test's). The body's last output is the reason
# for a pass; a thrown 'SKIP: ...' skips, any other error fails. -Arguments go to the body as its parameters: a body
# that wraps another must take it from there, since a name it looked up would find this function's own $Body.
function Invoke-Check([int]$Number, [string]$Name, [scriptblock]$Body, [object[]]$Arguments = @()) {
    if (-not (Test-Selected $Number $Only)) { return }
    if ($script:halt) { Add-Row (New-CheckRow $Number $Name 'SKIP' "not run: $($script:halt)"); return }
    try {
        Add-Row (New-CheckRow $Number $Name 'PASS' (@(& $Body @Arguments)[-1]))
    } catch {
        $message = $_.Exception.Message
        if ($message -like 'SKIP: *') { Add-Row (New-CheckRow $Number $Name 'SKIP' $message.Substring(6)) }
        else { Add-Row (New-CheckRow $Number $Name 'FAIL' $message) }
    }
}

if ($MyInvocation.InvocationName -eq '.') { return }

# ---- Driver (needs a desktop, UI Automation, a signed-in account and the release build) ----
$ErrorActionPreference = 'Stop'
Test-Only $Milestone $Only
$repoRoot = Split-Path -Parent $PSScriptRoot
$opts = Resolve-CheckOptions -RepoRoot $repoRoot -ExePath $ExePath -OutDir $OutDir
. (Join-Path $PSScriptRoot 'ram-run-ui.ps1')
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class MediaKey {
  [StructLayout(LayoutKind.Sequential)] struct Mouse { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
  [StructLayout(LayoutKind.Sequential)] struct Keyboard { public ushort vk, scan; public uint flags, time; public IntPtr extra; }
  [StructLayout(LayoutKind.Explicit)] struct Union { [FieldOffset(0)] public Mouse mouse; [FieldOffset(0)] public Keyboard key; }
  [StructLayout(LayoutKind.Sequential)] struct Input { public uint type; public Union data; }
  [DllImport("user32.dll", SetLastError=true)] static extern uint SendInput(uint n, Input[] inputs, int size);
  // A key down and up, as the extended key a keyboard's media button sends.
  public static bool Press(ushort vk) {
    var both = new Input[2];
    for (int i = 0; i < 2; i++) { both[i].type = 1; both[i].data.key.vk = vk; both[i].data.key.flags = (uint)(i == 0 ? 1 : 3); }
    return SendInput(2, both, Marshal.SizeOf(typeof(Input))) == 2;
  }
}
'@
New-Item -ItemType Directory -Force $opts.OutDir | Out-Null

$Playlist = 'Milestone check'
$SongCount = 8
$script:rows = @()
$script:halt = $null
$script:songs = @()
# Rows that have sounded. Check 5 rests on this and on the songs seen being resolved.
$script:played = [Collections.Generic.HashSet[int]]::new()
# The song each yt-dlp process seen was started for.
$script:resolvedBy = @{}
$app = $null

function Log([string]$Message) {
    $line = "$(Get-Date -f HH:mm:ss) $Message"
    Add-Content (Join-Path $opts.OutDir 'log.txt') $line
    Write-Host $line
}

# Polls until the probe says yes. Returns the seconds it took.
function Wait-Until([scriptblock]$Probe, [double]$Seconds, [string]$Failure, [int]$PollMs = 250) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        if (& $Probe) { return $clock.Elapsed.TotalSeconds }
        if ($clock.Elapsed.TotalSeconds -gt $Seconds) { throw $Failure }
        Start-Sleep -Milliseconds $PollMs
    }
}

# ---- Elements, by their exact names (song titles may hold any character) ----
function Find-Named([string]$Name, [string]$TypeName, $Under) {
    if (-not $Under) { $Under = $script:AE::FromHandle($app.Hwnd) }
    $cond = [System.Windows.Automation.AndCondition]::new(
        [System.Windows.Automation.PropertyCondition]::new($script:AE::NameProperty, $Name),
        [System.Windows.Automation.PropertyCondition]::new($script:AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::$TypeName))
    $Under.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
}
function Get-Named([string]$Name, [string]$TypeName, $Under, [double]$Seconds = 15) {
    $found = @{}
    $null = Wait-Until { $found.it = Find-Named $Name $TypeName $Under; $found.it } $Seconds "no $TypeName '$Name'"
    $found.it
}
function Get-Pattern($Element, [string]$Name) {
    $id = ("System.Windows.Automation.${Name}Pattern" -as [type])::Pattern
    $pattern = $null
    if ($Element.TryGetCurrentPattern($id, [ref]$pattern)) { $pattern }
}
# A plain button is invoked, a pressed/unpressed one toggled.
function Press($Element) {
    if ($p = Get-Pattern $Element 'Invoke') { $p.Invoke() }
    elseif ($p = Get-Pattern $Element 'Toggle') { $p.Toggle() }
    else { throw "cannot press '$($Element.Current.Name)'" }
}
function Press-Named([string]$Name, [string]$TypeName = 'Button', $Under) { Press (Get-Named $Name $TypeName $Under) }
function Get-Descendants($Element) {
    $Element.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
}
function Press-Player([string]$Name) { Press-Named $Name 'Button' (Get-Named 'Player' 'Group') }
# Opens the Search page with an empty field: typing in the top bar's box opens it.
function Open-Search {
    $box = Get-Pattern (Get-Named 'Search for songs' 'Edit') 'Value'
    $box.SetValue(' '); $box.SetValue('')
}

# ---- What the app shows ----
# What the player bar says, or nothing while it is being redrawn.
function Get-Player {
    try {
        $bar = Find-Named 'Player' 'Group'
        if (-not $bar) { return }
        $v = [ordered]@{ Title = $null; Button = $null; Status = $null; Repeat = $null; Shuffle = $null; Position = 0.0; Duration = 0.0 }
        foreach ($e in (Get-Descendants $bar)) {
            $name = $e.Current.Name
            $type = $e.Current.ControlType
            if ($type -eq [System.Windows.Automation.ControlType]::Button) {
                if ($name -cmatch '^Like (.+)$') { $v.Title = $Matches[1] }
                elseif ($name -cin 'Play', 'Pause') { $v.Button = $name }
                elseif ($name -cin 'Repeat', 'Repeat all', 'Repeat one') { $v.Repeat = $name }
                elseif ($name -ceq 'Shuffle') { $v.Shuffle = [string](Get-Pattern $e 'Toggle').Current.ToggleState }
            } elseif ($type -eq [System.Windows.Automation.ControlType]::Slider) {
                if ($name -ceq 'Seek') { $r = (Get-Range $e).Current; $v.Position = $r.Value; $v.Duration = $r.Maximum }
            } elseif ($status = ConvertTo-Status $name) { $v.Status = $status }
        }
        [pscustomobject]$v
    } catch [System.Windows.Automation.ElementNotAvailableException] { }
}
# The buttons in the queue panel and the heading above autoplay's songs, in order. No other text: a row could be a song
# named "Move ...".
function Get-QueueNames {
    $panel = Find-Named 'Queue' 'Group'
    if (-not $panel) { throw 'the queue panel is not open' }
    $button = [System.Windows.Automation.ControlType]::Button
    $text = [System.Windows.Automation.ControlType]::Text
    @(Get-Descendants $panel | ForEach-Object { $_.Current } | Where-Object {
            $_.ControlType -eq $button -or ($_.ControlType -eq $text -and $_.Name -ceq $AutoplayHeading) } | ForEach-Object Name)
}
function Get-Queue { Get-QueueTitles @(Get-QueueNames | Where-Object { $_ -cne $AutoplayHeading }) }
# Without the songs autoplay added, which it may do whenever the queue runs short.
function Get-OwnQueue { Get-QueueTitles (Select-OwnQueue (Get-QueueNames)) }
function Title([int]$Row) { $script:songs[$Row - 1].Title }
function PlayName([int]$Row) { "Play $(Title $Row) by $($script:songs[$Row - 1].Artists)" }
function Now {
    $v = Get-Player
    if (-not $v) { return 'no player' }
    "row $(Format-Rows @($v.Title) $script:songs), button $($v.Button), status $(if ($v.Status) { $v.Status } else { 'none' })"
}

function Assert-Queue([int[]]$Rows, [string]$What) {
    $want = @($Rows | ForEach-Object { Title $_ })
    $seen = @{ titles = @() }
    try { $null = Wait-Until { $seen.titles = @(Get-OwnQueue); Test-SameList $want $seen.titles } 10 'queue' }
    catch { throw "$What - queue shows rows $(Format-Rows $seen.titles $script:songs), expected $(Format-Rows $want $script:songs)" }
}
function Assert-Current([int]$Row, [double]$Seconds = 10) {
    try { $null = Wait-Until { (Get-Player).Title -ceq (Title $Row) } $Seconds 'current' }
    catch { throw "row $Row is not current ($(Now))" }
}
# The row is current and its sound moves on. Returns the seconds it took.
function Wait-Playing([int]$Row, [double]$Seconds = 60) {
    $seen = @{ first = $null }
    try {
        Wait-Until {
            $null = Get-Resolvers
            $v = Get-Player
            if (-not $v) { return $false }
            if ($v.Status -ceq 'Could not play') { $script:halt = "row $Row could not be played"; throw $script:halt }
            if ($v.Title -cne (Title $Row) -or $v.Button -cne 'Pause' -or $v.Status) { $seen.first = $null; return $false }
            if ($null -eq $seen.first) { $seen.first = $v.Position; return $false }
            if ($v.Position -le $seen.first) { return $false }
            [void]$script:played.Add($Row)
            $true
        } $Seconds 'not playing'
    } catch {
        if ($script:halt) { throw }
        throw "row $Row did not start playing in $Seconds s ($(Now))"
    }
}
function Wait-Button([string]$Button, [string]$What, [double]$Seconds = 10) {
    try { $null = Wait-Until { (Get-Player).Button -ceq $Button } $Seconds 'button' }
    catch { throw "$What - the player does not show $Button ($(Now))" }
}

# The app's yt-dlp processes that run now, each by its id and start time, as Windows uses an id again.
function Get-Resolvers {
    $dir = Split-Path -Parent $opts.ExePath
    $runs = @(Get-Process yt-dlp* -ErrorAction SilentlyContinue |
            Where-Object { Test-ResolverPath $_.Path $dir (Join-Path $env:LOCALAPPDATA 'dev.lumen.player\yt-dlp-update') } |
            # One that ends while it is read has no start time any more, and is not running.
            ForEach-Object { if ($began = $_.StartTime) { "$($_.Id)/$($began.Ticks)" } })
    foreach ($run in $runs) {
        if ($script:resolvedBy.ContainsKey($run)) { continue }
        # Gone again before it could be asked: tried once more on the next look.
        $video = Get-ResolvedId (Get-CimInstance Win32_Process -Filter "ProcessId=$(($run -split '/')[0])" -ErrorAction SilentlyContinue).CommandLine
        if ($video) { $script:resolvedBy[$run] = $video }
    }
    $runs
}
# The YouTube Music id of a playlist row, or nothing for a song from elsewhere.
function Get-YouTubeId([int]$Row) {
    . (Join-Path $PSScriptRoot 'milestone-check-m5.ps1')
    $sql = 'SELECT (SELECT source_id FROM track_sources WHERE track_id = e.track_id AND kind = ''youtube'') AS id ' +
    "FROM playlist_entries e JOIN playlists p ON p.id = e.playlist_id WHERE p.name = $(Format-Sql $Playlist) ORDER BY e.position"
    @(Invoke-Sql $sql query)[$Row - 1].id
}
# Until no stream has been resolved for 8 s, which is longer than the app's 5 s spacing between runs.
function Wait-Quiet {
    $quiet = [Diagnostics.Stopwatch]::StartNew()
    $null = Wait-Until { if (@(Get-Resolvers).Count) { $quiet.Restart() }; $quiet.Elapsed.TotalSeconds -ge 8 } 120 'streams were still being resolved after 120 s'
}

# ---- Actions ----
function Open-Playlist {
    Press-Named "$Playlist, playlist" 'Hyperlink'
    # Only the playlist page has this button; the search results share the Play buttons.
    $null = Get-Named "Remove $(Title 1) from this playlist" 'Button'
    $null = Get-Named (PlayName 1) 'Button'
}
function Start-Row([int]$Row) {
    Open-Playlist
    Press-Named (PlayName $Row)
    Assert-Current $Row
}
function Seek-NearEnd {
    $range = Get-Range (Get-Named 'Seek' 'Slider' (Get-Named 'Player' 'Group'))
    $range.SetValue($range.Current.Maximum - 6000)
}
# Previous goes back within the first 3 s of a song and restarts it later, which takes a second press.
function Step-Back([int]$From, [int]$To, [scriptblock]$Send) {
    & $Send
    try { Assert-Current $To 3; return '' } catch { }
    $v = Get-Player
    if ($v.Title -cne (Title $From) -or $v.Position -gt 3000) { throw "Previous neither went back nor restarted ($(Now))" }
    & $Send
    Assert-Current $To
    ' (first press restarted the song)'
}

# ---- The Windows media session ----
function Invoke-Media([string]$Action = 'read') {
    $out = & powershell.exe -NoProfile -NonInteractive -File (Join-Path $PSScriptRoot 'milestone-check-media.ps1') -Action $Action
    if ($LASTEXITCODE -ne 0 -or -not $out) { throw "the media session call '$Action' failed" }
    [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String(@($out)[-1])) | ConvertFrom-Json
}
function Assert-Session([int]$Row, [string]$Status) {
    $seen = @{ m = $null }
    try {
        $null = Wait-Until {
            $seen.m = Invoke-Media
            $seen.m.found -and $seen.m.title -ceq (Title $Row) -and $seen.m.artist -ceq $script:songs[$Row - 1].Artists -and $seen.m.status -ceq $Status
        } 15 'session' 500
    } catch {
        $m = $seen.m
        if (-not $m -or -not $m.found) { throw 'Windows has no media session for Lumen' }
        throw "media session: title of row $(Format-Rows @($m.title) $script:songs) (expected $Row), artist match $($m.artist -ceq $script:songs[$Row - 1].Artists), status $($m.status) (expected $Status)"
    }
}

# ---- Running the checks ----
function Add-Row($Row) {
    $script:rows += $Row
    Log "check $($Row.Number) $($Row.Result): $($Row.Reason)"
}

# Puts the song of -Row, which is on show, into the playlist as its entry -Row; the first one makes the playlist.
function Add-ToPlaylist([int]$Row) {
    Press-Named "Add $(Title $Row) to a playlist"
    if ($Row -eq 1) {
        (Get-Pattern (Get-Named 'Name of a new playlist' 'Edit') 'Value').SetValue($Playlist)
        Start-Sleep -Milliseconds 300
        Press-Named 'Make and add'
    } else {
        # The picker's button reads as the name and how many songs it holds.
        $held = if ($Row -eq 2) { '1 song' } else { "$($Row - 1) songs" }
        $dialog = @{}
        $null = Wait-Until {
            $dialog.choice = @(Find-All $app 'Button' | Where-Object { $_.Current.Name -cmatch "^$Playlist\s*$held$" })[0]
            $dialog.choice
        } 15 "the playlist picker does not offer '$Playlist' with $held"
        Press $dialog.choice
    }
    $null = Wait-Until { -not (Find-Named 'Name of a new playlist' 'Edit') } 10 'the playlist picker stayed open'
}

# One search, then the first songs of the result go into a new playlist. -Source is the search's source chip; without
# one, every connected service adds songs.
function Initialize-Playlist([int]$Count = $SongCount, [string]$Source) {
    Press-Named 'Home' 'Hyperlink'
    (Get-Range (Get-Slider $app '^Volume$')).SetValue(0)
    $queue = Get-Named 'Queue' 'Button' (Get-Named 'Player' 'Group')
    (Get-Pattern $queue 'ExpandCollapse').Expand()
    $null = Get-Named 'Queue' 'Group'
    Open-Search
    # Chosen while there is no query, so nothing is asked.
    if ($Source) { (Get-Pattern (Get-Named $Source 'RadioButton') 'SelectionItem').Select() }
    (Get-Pattern (Get-Named 'Songs' 'RadioButton') 'SelectionItem').Select()
    Start-Sleep 1
    if (-not (Submit-Search $app $Query '^Add .+ to a playlist$')) { throw 'the search showed no songs' }
    Start-Sleep 3
    $names = @(Find-All $app 'Button' | ForEach-Object { $_.Current.Name })
    Log "search done, $(@($names | Where-Object { $_ -cmatch '^Add .+ to a playlist$' }).Count) song rows shown"
    $script:songs = @(Select-Songs $names -Count $Count)
    foreach ($row in 1..$Count) { Add-ToPlaylist $row }
    Open-Playlist
    $want = @(1..$Count | ForEach-Object { PlayName $_ })
    $titleOf = @{}
    foreach ($row in 1..$Count) { $titleOf[(PlayName $row)] = Title $row }
    # The rows are drawn a moment after the page opens.
    $deadline = (Get-Date).AddSeconds(5)
    do {
        $got = @(Find-All $app 'Button' | ForEach-Object { $_.Current.Name } | Where-Object { $_ -cin $want })
        $same = Test-SameList $want $got
        if (-not $same) { Start-Sleep -Milliseconds 250 }
    } until ($same -or (Get-Date) -gt $deadline)
    if (-not $same) { throw "the playlist shows $($got.Count) of $Count rows in order: $(Format-Rows @($got | ForEach-Object { $titleOf[$_] }) $script:songs)" }
    Log "playlist of $Count songs ready"
}

# Closes the app, writes the table and ends the script.
function Complete-Run {
    if ($app) {
        try { Stop-App $app; Log "closed; leftover processes: $(@(Get-Process lumen, yt-dlp*, deno* -ErrorAction SilentlyContinue).Count)" }
        catch { Add-Row (New-CheckRow 0 'Close the app' 'FAIL' $_.Exception.Message) }
    }
    $table = Format-CheckTable $script:rows
    $table | Set-Content (Join-Path $opts.OutDir 'summary.md')
    $table
    Write-Host "Results in $($opts.OutDir)"
    exit (Get-ExitCode $script:rows)
}

if ($Milestone -ne 4) {
    # Milestones 6, 7 and 9 use the library helpers of Milestone 5, Milestones 6 and 9 also some of Milestone 7.
    . (Join-Path $PSScriptRoot 'milestone-check-m5.ps1')
    if ($Milestone -ge 6) { . (Join-Path $PSScriptRoot 'milestone-check-m7.ps1') }
    if ($Milestone -eq 6) { . (Join-Path $PSScriptRoot 'milestone-check-m6.ps1') }
    if ($Milestone -eq 9) {
        . (Join-Path $PSScriptRoot 'spotify-check.ps1')
        . (Join-Path $PSScriptRoot 'milestone-check-m9.ps1')
    }
    try { & "Invoke-Milestone$Milestone" }
    catch { Add-Row (New-CheckRow 0 'Setup' 'FAIL' $_.Exception.Message) }
    finally { Complete-Run }
}

try {
    # --list opens a throwaway library, so the user's own library is never touched.
    $app = Start-App $opts.ExePath @('--list')
    Log 'launched'
    Start-Sleep 5
    Initialize-Playlist

    # The order keeps the resolves few and leaves rows unresolved for the checks that need them.
    Invoke-Check 1 'Play a playlist from row 5' {
        Start-Row 5
        $took = Wait-Playing 5
        Assert-Queue 6, 7, 8 'after pressing row 5'
        "row 5 current and playing after $(Format-Seconds $took); queue shows rows 6,7,8"
    }

    Invoke-Check 3 'Add to queue, play next, remove, reorder' {
        if ((Get-Player).Title -cne (Title 5)) { Start-Row 5 }
        $null = Wait-Playing 5
        # Paused, so that editing the queue asks for no streams, and before the wait, which can outlast a short song.
        Press-Player 'Pause'; Wait-Button 'Play' 'pause'
        Wait-Quiet
        Open-Playlist
        Press-Named "Add $(Title 2) to the queue"; Assert-Queue 6, 7, 8, 2 'add to queue'
        Press-Named "Queue $(Title 1) to play next"; Assert-Queue 1, 6, 7, 8, 2 'play next'
        Press-Named "Remove $(Title 7) from the queue"; Assert-Queue 1, 6, 8, 2 'remove'
        # The handle moves its row with the arrow keys.
        $before = @(1, 6, 8, 2 | ForEach-Object { Title $_ })
        $after = @(1, 8, 6, 2 | ForEach-Object { Title $_ })
        $previous = [Win]::GetForegroundWindow()
        try {
            $sends = Invoke-KeyMove -Before $before -After $after -Read { Get-OwnQueue } -Send {
                if (-not (Set-AppForeground $app)) { throw 'could not bring the window to the foreground' }
                Send-AppKey $app (Get-Named "Move $(Title 8)" 'Button') 0x26 0x48 -Extended -MustFocus
            }
        } catch {
            throw "move up - $($_.Exception.Message); queue shows rows $(Format-Rows @(Get-OwnQueue) $script:songs), expected 1,8,6,2"
        } finally { [void][Win]::SetForegroundWindow($previous) }
        $note = if ($sends -gt 1) { ' (the first key press moved nothing, the second did)' } else { '' }
        "add: 6,7,8,2; play next: 1,6,7,8,2; remove 7: 1,6,8,2; arrow up on 8: 1,8,6,2$note"
    }

    Invoke-Check 2 'Next, Previous and a natural song end' {
        Start-Row 5
        $null = Wait-Playing 5
        Press-Player 'Next'
        $null = Wait-Playing 6; Assert-Queue 7, 8 'Next'
        $note = Step-Back 6 5 { Press-Player 'Previous' }
        $null = Wait-Playing 5; Assert-Queue 6, 7, 8 'Previous'
        Seek-NearEnd
        Assert-Current 6 45
        $null = Wait-Playing 6; Assert-Queue 7, 8 'song end'
        "Next 5>6, Previous 6>5$note, end of 5 moved on to 6; queue followed each time"
    }

    # Row 7 has not played yet: only resolving ahead can have its stream. The skip lets the app resolve one song further
    # on, such as one autoplay added, but none it has resolved already.
    Invoke-Check 5 'Skip to a song resolved ahead resolves nothing again' {
        if ((Get-Player).Title -cne (Title 6)) { Start-Row 6 }
        $null = Wait-Playing 6
        Wait-Quiet
        if ($script:played.Contains(7)) { throw 'SKIP: row 7 had already played, so its stream may be kept from that' }
        $before = @($script:resolvedBy.Values | Sort-Object -Unique)
        $earlier = @($script:resolvedBy.Keys)
        $row7 = Get-YouTubeId 7
        if (-not $row7) { throw 'SKIP: row 7 is not a YouTube Music song' }
        if ($row7 -cnotin $before) { throw 'row 7 was not seen being resolved ahead' }
        $button = Get-Named 'Next' 'Button' (Get-Named 'Player' 'Group')
        $started = [Collections.Generic.HashSet[string]]::new()
        $seen = @{ first = $null; playing = $null }
        $clock = [Diagnostics.Stopwatch]::StartNew()
        Press $button
        while ($clock.Elapsed.TotalSeconds -lt 10) {
            foreach ($run in @(Get-Resolvers)) { [void]$started.Add($run) }
            if ($null -eq $seen.playing) {
                $v = Get-Player
                if ($v -and $v.Title -ceq (Title 7) -and $v.Button -ceq 'Pause' -and -not $v.Status) {
                    if ($null -eq $seen.first) { $seen.first = $v.Position }
                    elseif ($v.Position -gt $seen.first) { $seen.playing = $clock.Elapsed.TotalSeconds }
                }
            }
            Start-Sleep -Milliseconds 100
        }
        $new = @($started | Where-Object { $_ -notin $earlier })
        $unknown = @($new | Where-Object { -not $script:resolvedBy.ContainsKey($_) })
        if ($unknown.Count) { throw "$($unknown.Count) yt-dlp process(es) started after Next for a song that could not be read" }
        $again = @($new | Where-Object { $script:resolvedBy[$_] -cin $before })
        if ($again.Count) { throw "$($again.Count) song(s) resolved earlier were resolved again within 10 s of Next" }
        if ($new.Count -gt 1) { throw "$($new.Count) yt-dlp processes started within 10 s of Next" }
        if ($null -eq $seen.playing -or $seen.playing -gt 5) { throw "row 7 was not seen moving within 5 s of Next ($(Now))" }
        "row 7, never played before, clock moving $(Format-Seconds $seen.playing) after Next (it steps once a second); no song resolved again in 10 s, new songs resolved ahead: $($new.Count)"
    }

    Invoke-Check 6 'Media keys with the window in the background' {
        if ((Get-Player).Title -cne (Title 7)) { Start-Row 7 }
        $null = Wait-Playing 7
        $m = Invoke-Media
        switch (Get-MediaKeyVerdict @($m.apps) $m.current) {
            'none' { throw 'Windows has no media session for Lumen' }
            'other' { throw 'SKIP: another app holds the current Windows media session, so the keys were not pressed' }
        }
        # A media key goes through the window in front. With the desktop in front, a simulated one reached no
        # session, and Windows can leave the focus on a window minimized by another process. So a plain window of
        # this script takes the focus.
        Add-Type -AssemblyName System.Windows.Forms
        $front = [System.Windows.Forms.Form]::new()
        $front.Text = 'Media key check'
        $other = [System.Windows.Forms.Screen]::AllScreens | Where-Object { -not $_.Primary } | Select-Object -First 1
        if ($other) {
            $front.StartPosition = 'Manual'
            $area = $other.WorkingArea
            $front.Location = [System.Drawing.Point]::new(
                $area.X + [int](($area.Width - $front.Width) / 2), $area.Y + [int](($area.Height - $front.Height) / 2))
        }
        function Send-Key([int]$Code) {
            if (-not [MediaKey]::Press($Code)) { throw 'SendInput was refused' }
            # That window has to handle the key for it to go on.
            foreach ($i in 1..25) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 20 }
        }
        try {
            [void][Win]::ShowWindow($app.Hwnd, 6)
            $front.Show()
            if (-not (Set-WindowForeground $front.Handle)) { throw 'another window could not take the focus' }
            if (-not [Win]::IsIconic($app.Hwnd)) { throw 'the window did not minimize' }
            Start-Sleep 1
            Send-Key 0xB3; Wait-Button 'Play' 'play/pause key'
            Start-Sleep 1
            Send-Key 0xB3; Wait-Button 'Pause' 'second play/pause key'
            $null = Wait-Playing 7
            Send-Key 0xB0; $null = Wait-Playing 8
            $note = Step-Back 8 7 { Send-Key 0xB1 }
            $null = Wait-Playing 7
        } finally { $front.Close(); [void][Win]::ShowWindow($app.Hwnd, 9); Start-Sleep 1 }
        "minimized: play/pause paused and resumed, next 7>8, previous 8>7$note"
    }

    Invoke-Check 7 'Windows media session shows the song and its buttons work' {
        if ((Get-Player).Title -cne (Title 7)) { Start-Row 7 }
        $null = Wait-Playing 7
        Assert-Session 7 'Playing'
        if (-not (Invoke-Media 'toggle').accepted) { throw 'TryTogglePlayPause was refused' }
        Wait-Button 'Play' 'session play/pause'; Assert-Session 7 'Paused'
        if (-not (Invoke-Media 'toggle').accepted) { throw 'the second TryTogglePlayPause was refused' }
        Wait-Button 'Pause' 'second session play/pause'; $null = Wait-Playing 7; Assert-Session 7 'Playing'
        if (-not (Invoke-Media 'next').accepted) { throw 'TrySkipNext was refused' }
        $null = Wait-Playing 8; Assert-Session 8 'Playing'
        $note = Step-Back 8 7 { if (-not (Invoke-Media 'previous').accepted) { throw 'TrySkipPrevious was refused' } }
        $null = Wait-Playing 7; Assert-Session 7 'Playing'
        "title, artist and state matched; TryTogglePlayPause, TrySkipNext and TrySkipPrevious worked$note"
    }

    # Row 1 has not played or been resolved yet, so it has to load.
    Invoke-Check 8 'Pause while a song is loading never stays loading' {
        Open-Playlist
        # Found beforehand, so the press follows the loading state at once.
        $bar = Get-Named 'Player' 'Group'
        Press-Named (PlayName 1)
        $null = Wait-Until { $v = Get-Player; $v.Title -ceq (Title 1) -and $v.Status -ceq 'Loading…' } 5 'row 1 was never seen loading' 50
        Press-Named 'Pause' 'Button' $bar
        $left = Wait-Until { $v = Get-Player; $v -and $v.Button -ceq 'Play' -and $v.Status -cnotin 'Loading…', 'Reconnecting…' } 30 'still loading 30 s after Pause'
        # Its stream arrives meanwhile, which must not start it or bring the loading back.
        Wait-Quiet
        $v = Get-Player
        if ($v.Button -cne 'Play' -or $v.Status) { throw "did not stay paused once the stream arrived ($(Now))" }
        Press-Player 'Play'
        $took = Wait-Playing 1
        "paused while loading, left loading within $(Format-Seconds $left), stayed paused, played $(Format-Seconds $took) after Play"
    }

    Invoke-Check 4 'Shuffle, repeat all and repeat one' {
        if ((Get-Player).Title -cne (Title 1)) { Start-Row 1 }
        $null = Wait-Playing 1
        # Paused, so that shuffling asks for no streams.
        Press-Player 'Pause'; Wait-Button 'Play' 'pause'
        $listed = 2..8
        Assert-Queue $listed 'before shuffle'
        $ordered = @(Get-OwnQueue)
        Press-Player 'Shuffle'
        $seen = @{}
        $null = Wait-Until { $seen.q = @(Get-OwnQueue); (Get-Player).Shuffle -ceq 'On' -and -not (Test-SameList $ordered $seen.q) } 10 'shuffle on did not change the order'
        if (-not (Test-SameList @($ordered | Sort-Object -CaseSensitive) @($seen.q | Sort-Object -CaseSensitive))) { throw 'shuffle changed which songs wait' }
        $shuffled = Format-Rows $seen.q $script:songs
        Press-Player 'Shuffle'
        Assert-Queue $listed 'shuffle off'
        try {
            Press-Player 'Repeat'
            $null = Wait-Until { (Get-Player).Repeat -ceq 'Repeat all' } 10 'repeat all did not turn on'
            Start-Row 8
            $null = Wait-Playing 8
            Seek-NearEnd
            Assert-Current 1 45
            $null = Wait-Playing 1; Assert-Queue $listed 'repeat all wrap'
            if (@(Get-Queue).Count -ne $listed.Count) { throw 'repeat all is on and autoplay added songs' }
            Press-Player 'Repeat all'
            $null = Wait-Until { (Get-Player).Repeat -ceq 'Repeat one' } 10 'repeat one did not turn on'
            Seek-NearEnd
            $null = Wait-Until { $v = Get-Player; $v.Position -ge $v.Duration - 7000 } 5 'the seek did not land near the end'
            $null = Wait-Until { $v = Get-Player; $v.Title -ceq (Title 1) -and $v.Position -lt 15000 } 45 'repeat one did not start row 1 again'
            $null = Wait-Playing 1; Assert-Queue $listed 'repeat one'
            if (@(Get-Queue).Count -ne $listed.Count) { throw 'repeat one is on and autoplay added songs' }
        } finally {
            foreach ($i in 1..2) {
                $mode = (Get-Player).Repeat
                if ($mode -and $mode -cne 'Repeat') { Press-Player $mode; Start-Sleep 1 }
            }
        }
        "shuffle on: $shuffled, off: 2..8; repeat all went from the end of row 8 to row 1; repeat one replayed row 1"
    }

    Invoke-Check 9 'Home shows recently played, liked songs and playlists' {
        $v = Get-Player
        $row = 0
        foreach ($i in 1..$SongCount) { if ($v.Title -ceq (Title $i)) { $row = $i } }
        if (-not $row) { Start-Row 1; $null = Wait-Playing 1; $row = 1 }
        $like = Get-Named "Like $(Title $row)" 'Button' (Get-Named 'Player' 'Group')
        if ([string](Get-Pattern $like 'Toggle').Current.ToggleState -ne 'On') { Press $like }
        Start-Sleep 2
        Press-Named 'Home' 'Hyperlink'
        $card = "Play $(Title $row), $($script:songs[$row - 1].Artists)"
        foreach ($shelf in 'Listen again', 'Liked songs') {
            $group = Get-Named $shelf 'Group'
            try { $null = Get-Named $card 'Button' $group }
            catch { throw "'$shelf' has no card for row $row" }
        }
        $group = Get-Named 'Your playlists' 'Group'
        $null = Get-Named "$Playlist, playlist, $SongCount songs" 'Hyperlink' $group
        "row $row, played and liked, is on both song shelves; the playlist of $SongCount is under Your playlists"
    }
} catch {
    Add-Row (New-CheckRow 0 'Setup' 'FAIL' $_.Exception.Message)
} finally {
    Complete-Run
}
