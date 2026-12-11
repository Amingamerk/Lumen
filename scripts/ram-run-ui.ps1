# UIA helpers for driving the release app without a DevTools port. Dot-sourced by ram-run.ps1 and
# milestone-check.ps1.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class Win {
  public delegate bool Proc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(Proc p, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr h, Proc p, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  static string Cls(IntPtr h){ var s=new StringBuilder(256); GetClassName(h,s,256); return s.ToString(); }
  static string Txt(IntPtr h){ var s=new StringBuilder(256); GetWindowText(h,s,256); return s.ToString(); }
  public static List<string> Top(uint pid){ var r=new List<string>(); EnumWindows((h,l)=>{uint p; GetWindowThreadProcessId(h,out p); if(p==pid) r.Add(h.ToInt64()+"|"+Cls(h)+"|"+IsWindowVisible(h)+"|"+Txt(h)); return true;},IntPtr.Zero); return r; }
  public static List<string> Children(IntPtr parent){ var r=new List<string>(); EnumChildWindows(parent,(h,l)=>{r.Add(h.ToInt64()+"|"+Cls(h)); return true;},IntPtr.Zero); return r; }
}
'@
$script:AE = [System.Windows.Automation.AutomationElement]
$script:Measure = Join-Path $PSScriptRoot 'measure-ram.ps1'

function Get-Hwnd([int]$ProcessId, [string]$Class = 'Tauri Window', [string]$Title) {
    foreach ($w in [Win]::Top($ProcessId)) {
        $h, $c, $v, $t = $w -split '\|', 4
        if ($c -eq $Class -and $v -eq 'True' -and (-not $Title -or $t -eq $Title)) { return [IntPtr][long]$h }
    }
}
function Start-App([Parameter(Mandatory)][string]$Exe, [string[]]$Arguments = @()) {
    if (Get-Process lumen -ErrorAction SilentlyContinue) { throw 'lumen already running' }
    # The app inherits this, so it opens off the primary screen. A caller's own value wins.
    $screen = $env:LUMEN_TEST_SCREEN
    try {
        if (-not $screen) { $env:LUMEN_TEST_SCREEN = 'secondary' }
        # Closing the window must end the app (Stop-App waits for that), not keep it in the tray.
        $p = Start-Process $Exe -ArgumentList (@($Arguments) + '--quit-on-close') -PassThru
    } finally { $env:LUMEN_TEST_SCREEN = $screen }
    $deadline = (Get-Date).AddSeconds(15)
    while (-not ($h = Get-Hwnd $p.Id)) { if ((Get-Date) -gt $deadline) { throw 'no window' }; Start-Sleep -Milliseconds 200 }
    [pscustomobject]@{ Id = $p.Id; Hwnd = $h; Process = $p }
}
function Stop-App($App) {
    $ids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($App.Id)" | ForEach-Object ProcessId)
    [void][Win]::PostMessage($App.Hwnd, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
    $deadline = (Get-Date).AddSeconds(20)
    while (Get-Process -Id (@($App.Id) + $ids) -ErrorAction SilentlyContinue) {
        if ((Get-Date) -gt $deadline) { Stop-Process -Id $App.Id -Force -Confirm:$false; throw 'app did not exit' }
        Start-Sleep -Milliseconds 250
    }
}
function Find-All($App, [string]$TypeName) {
    $root = $script:AE::FromHandle($App.Hwnd)
    $cond = [System.Windows.Automation.Condition]::TrueCondition
    if ($TypeName) {
        $type = [System.Windows.Automation.ControlType]::$TypeName
        $cond = [System.Windows.Automation.PropertyCondition]::new($script:AE::ControlTypeProperty, $type)
    }
    $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
}
function Find-Element($App, [string]$Pattern, [string]$TypeName, [int]$TimeoutSeconds = 15) {
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ($true) {
        foreach ($e in (Find-All $App $TypeName)) { if ($e.Current.Name -match $Pattern) { return $e } }
        if ((Get-Date) -gt $deadline) { throw "no element '$Pattern' $TypeName" }
        Start-Sleep -Milliseconds 500
    }
}
function Invoke-Element($Element) { $Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }
function Get-Slider($App, [string]$Pattern) { Find-Element $App $Pattern 'Slider' }
function Get-Range($Element) { $Element.GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern) }
function Show-Tree($App) {
    foreach ($e in (Find-All $App)) {
        $n = $e.Current.Name
        $t = $e.Current.ControlType.ProgrammaticName -replace 'ControlType.', ''
        if ($n -and $t -in 'Button', 'Hyperlink', 'Edit', 'Slider', 'RadioButton') { "$t | $n" }
    }
}
# Windows may refuse SetForegroundWindow, so the foreground thread's input queue is shared for the call.
# Only the focus is retried.
function Set-WindowForeground([IntPtr]$Hwnd) {
    foreach ($try in 1..10) {
        $other = [uint32]0
        $fg = [Win]::GetWindowThreadProcessId([Win]::GetForegroundWindow(), [ref]$other)
        $me = [Win]::GetCurrentThreadId()
        [void][Win]::AttachThreadInput($me, $fg, $true)
        [void][Win]::BringWindowToTop($Hwnd); [void][Win]::SetForegroundWindow($Hwnd)
        [void][Win]::AttachThreadInput($me, $fg, $false)
        Start-Sleep -Milliseconds 400
        if ([Win]::GetForegroundWindow() -eq $Hwnd) { return $true }
        Start-Sleep 3
    }
    $false
}
function Set-AppForeground($App) { Set-WindowForeground $App.Hwnd }
# Posts one key to an element. Posted keys reach the web view only while its window has the focus; with -MustFocus
# nothing is posted until the window is in front and the element reports the keyboard focus.
function Send-AppKey($App, $Element, [int]$Key, [int]$ScanCode, [switch]$Extended, [int]$Char = 0, [switch]$MustFocus) {
    $web = [IntPtr][long](([Win]::Children($App.Hwnd) | Where-Object { $_ -match 'Chrome_RenderWidgetHostHWND' } | Select-Object -First 1) -split '\|')[0]
    [void][Win]::SetForegroundWindow($App.Hwnd); Start-Sleep -Milliseconds 400
    $Element.SetFocus(); Start-Sleep -Milliseconds 400
    if ($MustFocus) {
        $deadline = (Get-Date).AddSeconds(5)
        while ([Win]::GetForegroundWindow() -ne $App.Hwnd -or -not $Element.Current.HasKeyboardFocus) {
            if ((Get-Date) -gt $deadline) { throw 'the element did not get the keyboard focus' }
            Start-Sleep -Milliseconds 100
        }
    }
    $down = [long](1 -bor ($ScanCode -shl 16) -bor $(if ($Extended) { 1 -shl 24 } else { 0 }))
    [void][Win]::PostMessage($web, 0x100, [IntPtr]$Key, [IntPtr]$down)
    if ($Char) { [void][Win]::PostMessage($web, 0x102, [IntPtr]$Char, [IntPtr]$down) }
    [void][Win]::PostMessage($web, 0x101, [IntPtr]$Key, [IntPtr]($down -bor 0xC0000000L))
}
# Types the query into the top bar's search box, which opens Search, and presses Enter. A posted Enter is sometimes lost, so it is sent
# at most twice, 10 s apart, and only if no button matching -Result showed. Returns whether one did.
function Submit-Search($App, [string]$Query, [string]$Result) {
    $box = Find-Element $App 'Search for songs' 'Edit'
    $box.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
    $previous = [Win]::GetForegroundWindow()
    if (-not (Set-AppForeground $App)) { throw 'could not bring the window to the foreground' }
    $found = $false
    foreach ($send in 1..2) {
        Send-AppKey $App $box 13 0x1C -Char 13
        Start-Sleep 1
        try { $null = Find-Element $App $Result 'Button' 10; $found = $true; break } catch { Write-Host "no results after send $send" }
    }
    [void][Win]::SetForegroundWindow($previous)
    $found
}
function Measure-Once($App, [int]$Wait = 30) {
    (& pwsh -NoProfile -File $script:Measure -ProcessId $App.Id -WaitSeconds $Wait -AsJson) | ConvertFrom-Json
}
function Start-Sampler($App, [int]$Seconds, [string]$Out) {
    Start-Process pwsh -NoNewWindow -PassThru -RedirectStandardOutput $Out -RedirectStandardError "$Out.err" -ArgumentList @(
        '-NoProfile', '-File', "`"$script:Measure`"", '-ProcessId', $App.Id, '-WaitSeconds', 0, '-SampleSeconds', $Seconds, '-AsJson')
}
