# Proves that no window of the app reaches those who watch a monitor, and that it can be seen the rest of the time, also
# from afar. Run it after a release build of both programs:
#   pwsh -Sta app\hidden.ps1
# It clicks through the app, moves each of its windows over a plain backdrop, and captures only that place. Nothing of
# that is kept. It takes about a minute, during which the backdrop covers every monitor. So that is all there is to see
# when it shares one, and nobody is let in. It keeps its settings apart, and puts back what was on the clipboard.
param([string]$folder = "$PSScriptRoot\..\target\release")
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
Add-Type @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class Win {
  delegate bool Each(IntPtr h, IntPtr l);
  public struct Box { public int L, T, R, B; }
  [DllImport("user32")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h, out Box r);
  [DllImport("user32")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int s, uint f);
  [DllImport("user32")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
  public static IntPtr[] Of(uint process) { var all = new List<IntPtr>(); EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); var c = new StringBuilder(99); GetClassNameW(h, c, 99); if (p == process && IsWindowVisible(h) && c.ToString() != "Winit Thread Event Target") all.Add(h); return true; }, IntPtr.Zero); return all.ToArray(); }
  [DllImport("user32", CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  public static string Title(IntPtr h) { var c = new StringBuilder(99); GetWindowTextW(h, c, 99); return c.ToString(); }
  public static string Class(IntPtr h) { var c = new StringBuilder(99); GetClassNameW(h, c, 99); return c.ToString(); }
  public static void Front(IntPtr h, int x, int y, bool move) { SetWindowPos(h, (IntPtr)(-1), x, y, 0, 0, move ? 0x11u : 0x13u); }
  // Below everything that is always on top, such as the backdrop.
  public static void Behind(IntPtr h) { SetWindowPos(h, (IntPtr)(-2), 0, 0, 0, 0, 0x13u); }
  [DllImport("user32")] static extern IntPtr WindowFromPoint(long p);
  // Whether only windows of these programs lie in this place, so that nothing else is captured.
  public static bool Ours(Box r, params uint[] ours) {
    for (int y = r.T + 4; y < r.B; y += 24) for (int x = r.L + 4; x < r.R; x += 24) {
      uint p; GetWindowThreadProcessId(WindowFromPoint(((long)y << 32) | (uint)x), out p);
      if (Array.IndexOf(ours, p) < 0) return false;
    }
    return true;
  }
  // How many pixels are not plain.
  public static long Other(IntPtr first, int width, int height, int plain) {
    long other = 0; var all = new int[width * height]; Marshal.Copy(first, all, 0, all.Length);
    foreach (int p in all) if ((p & 0xffffff) != plain) other++;
    return other;
  }
}
'@
$null = [Win]::SetProcessDpiAwarenessContext([IntPtr]-4)
$A = [Windows.Automation.AutomationElement]; $everything = [Windows.Automation.Condition]::TrueCondition
# Without words that only stand next to what has the same name.
function Find($name, $clickable) {
    foreach ($handle in [Win]::Of($app.Id)) {
        $window = $A::FromHandle($handle); $null = $window.FindFirst('Descendants', $everything)
        foreach ($e in $window.FindAll('Descendants', $everything)) { try { if ($e.Current.Name -like $name -and !($clickable -and $e.Current.ControlType -eq [Windows.Automation.ControlType]::Text)) { return $e } } catch {} }
    }
}
function Wait($name, $clickable) { foreach ($i in 1..150) { $e = Find $name $clickable; if ($e) { return $e }; Start-Sleep -Milliseconds 100 }; throw "there is no '$name'" }
function Click($name) {
    $e = Wait $name $true; $p = $null
    foreach ($kind in [Windows.Automation.InvokePattern], [Windows.Automation.SelectionItemPattern], [Windows.Automation.TogglePattern]) {
        if ($e.TryGetCurrentPattern($kind::Pattern, [ref]$p)) { if ($p -is [Windows.Automation.InvokePattern]) { $p.Invoke() } elseif ($p -is [Windows.Automation.TogglePattern]) { $p.Toggle() } else { $p.Select() }; Start-Sleep -Milliseconds 400; return }
    }
    throw "'$name' cannot be clicked"
}
# How much of a window's place does not look like the backdrop, in percent.
function Seen($h) {
    $r = New-Object Win+Box; $null = [Win]::GetWindowRect($h, [ref]$r)
    if (![Win]::Ours($r, $PID, $app.Id)) { throw 'Another window is in the way, and it is not captured. Please try again.' }
    $b = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T), ([Drawing.Imaging.PixelFormat]::Format32bppRgb)
    $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
    $d = $b.LockBits((New-Object Drawing.Rectangle 0, 0, $b.Width, $b.Height), 'ReadOnly', $b.PixelFormat)
    100 * [Win]::Other($d.Scan0, $b.Width, $b.Height, $plain) / $b.Width / $b.Height
    $b.UnlockBits($d); $b.Dispose()
}
$colour = [Drawing.Color]::FromArgb(24, 120, 90); $plain = $colour.ToArgb() -band 0xffffff; $failed = 0
# Looks at each window of the app on its own. $what is 'hidden' or 'seen'.
function Check($screen, $count, $what, $but) {
    $all = [Win]::Of($app.Id)
    if ($all.Count -lt $count) { throw "$screen should have $count windows, and has $($all.Count)" }
    # The controls come first, because they do not stay for long.
    $parts = foreach ($h in $all | Sort-Object { [Win]::Title($_) -notlike '*controls' }) {
        if ([Win]::Title($h) -eq $but) { continue }
        $all | Where-Object { $_ -ne $h } | ForEach-Object { [Win]::Behind($_) }
        # The controls keep to the video by themselves.
        [Win]::Front($h, 140, 140, [Win]::Title($h) -notlike '*controls')
        [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 300
        Seen $h
        if (![Win]::IsWindowVisible($h)) { throw "a window of '$screen' was gone too early" }
    }
    $range = $parts | Measure-Object -Minimum -Maximum
    $good = if ($what -eq 'hidden') { $range.Maximum -eq 0 } else { $range.Minimum -gt 25 }
    if (!$good) { $script:failed++ }
    '{0,-40} {1} window(s), should be {2}: {3:0.0}% to {4:0.0}% can be seen{5}' -f $screen, $range.Count, $what, $range.Minimum, $range.Maximum, $(if (!$good) { '   FAILED' })
}
function Search($field, $what) { (Wait $field).GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($what); Start-Sleep -Milliseconds 400 }
# The search leaves only one window, so that nothing has to be scrolled into sight. Monitors have a tab of their own.
function Pick($what, $button) {
    if ($what -like '*monitor*') { Click 'Entire screen' } else {
        Click 'Applications'
        Search 'Search' $what
    }
    Click $what; Click $button; $null = Wait 'Copy *-*'
}
# Someone wants to watch the present share, and is refused.
function Knock {
    $code = (Wait 'Copy *-*').Current.Name -replace '^Copy '
    $script:others += Start-Process "$folder\beam.exe" $code -PassThru -WindowStyle Hidden -RedirectStandardOutput "$log.2"
    $null = Wait '*: Let in'
}
# Text, pictures and files, and whether the files were copied or cut.
$was = [Windows.Forms.Clipboard]::GetDataObject(); $clip = New-Object Windows.Forms.DataObject
foreach ($kind in 'UnicodeText', 'Bitmap', 'PNG', 'FileDrop', 'Preferred DropEffect') { if ($was.GetDataPresent($kind)) { $data = $was.GetData($kind); if ($null -ne $data) { $clip.SetData($kind, $data) } } }
if ($was.GetFormats().Count -and !$clip.GetFormats().Count) { throw 'Something is on the clipboard that this test could not put back.' }
$area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$settings = New-Item -ItemType Directory "$([IO.Path]::GetTempPath())beam-$PID"
$back = New-Object Windows.Forms.Form -Property @{ Text = 'backdrop'; FormBorderStyle = 'None'; StartPosition = 'Manual'; Bounds = [Windows.Forms.SystemInformation]::VirtualScreen; BackColor = $colour; TopMost = $true; ShowInTaskbar = $false }
$shown = New-Object Windows.Forms.Form -Property @{ Text = 'only a test'; StartPosition = 'Manual'; Bounds = "$($area.Right - 320),$($area.Bottom - 240),300,200"; TopMost = $true }
$back.Show(); [Win]::Front($back.Handle, 0, 0, $false); [Windows.Forms.Application]::DoEvents()
# Closing the window ends it, as nobody is there for its menu beside the clock. And the first page has been answered.
$null = New-Item -ItemType Directory "$settings\beam"; Set-Content "$settings\beam\settings.txt" 'settingsVersion 3', 'general.keepRunningOnClose false', 'general.checkForUpdates false', 'sharing.floatingBar true'
$log = [IO.Path]::GetTempFileName(); $others = @()
$app = Start-Process "$folder\beam-app.exe" -PassThru -Environment @{ LOCALAPPDATA = "$settings" }
if ($app.WaitForExit(1000)) { throw 'beam runs already. Please close it first.' }
try {
    $null = Wait 'Start sharing'; Check 'home' 1 seen
    # A window that the command line can share, and the app too.
    $shown.Show(); [Windows.Forms.Application]::DoEvents()
    $host_ = Start-Process "$folder\beam.exe" '--window', '"only a test"', '--no-ask' -PassThru -WindowStyle Hidden -RedirectStandardOutput $log; $others += $host_
    foreach ($i in 1..100) { Start-Sleep -Milliseconds 200; $found = [regex]::Match("$(Get-Content -Raw $log)", 'Code: ([a-z-]+)'); if ($found.Success) { break } }
    $edit = (Wait 'Code from your friend').GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern); $edit.SetValue($found.Groups[1].Value); Start-Sleep -Milliseconds 300
    Click 'Watch with this code'
    foreach ($i in 1..150) { $video = [Win]::Of($app.Id) | Where-Object { [Win]::Class($_) -eq 'beam' }; if ($video) { break }; Start-Sleep -Milliseconds 100 }
    Start-Sleep -Milliseconds 700; $null = [Win]::PostMessageW($video, 0x200, 0, 0x640064); Start-Sleep -Milliseconds 200
    Check 'the video and its controls' 3 seen 'beam'
    # It stays open from here on, so it is looked at each time.

    Pick 'only a test' 'Start sharing'; Check 'sharing a window, with the code' 2 seen
    Knock; Check 'the question' 3 seen; Click '*: Refuse'
    # Viewers never see the bar, whatever is shared.
    Click 'Minimize to bar'; Start-Sleep -Milliseconds 500; Check 'the floating bar' 2 hidden "Your friend's screen"; Click 'Open the beam window'
    Click 'Change'; Click 'Share something else'; Pick 'Main monitor*' 'Share this instead'; Check 'a monitor instead' 2 hidden
    Click 'Stop sharing'; Start-Sleep 3; Check 'home again' 2 seen

    Pick 'Main monitor*' 'Start sharing'; Check 'sharing a monitor, with the code' 2 hidden
    $null = [Win]::PostMessageW($video, 0x200, 0, 0x650065); Start-Sleep -Milliseconds 200; Check 'the video and its controls' 3 hidden 'beam'
    Knock; Check 'the question' 3 hidden; Click '*: Refuse'
    Click 'Change'; Click 'Share something else'; $null = Wait 'Entire screen'; Check 'picker during that' 2 hidden; Click 'Go back'
    Click 'Pause'; Check 'paused' 2 hidden; Click 'Go on'
    Click 'Invite'; $null = Wait 'Copy code'; Check 'the invite' 2 hidden; Click 'Invite'
    Click 'Minimize to bar'; Start-Sleep -Milliseconds 500; Check 'the floating bar' 2 hidden; Click 'Open the beam window'
    $switch = 'Show beam while sharing a monitor'
    Click 'Open beam settings'; Click 'Privacy & security'; Check 'settings during that' 2 hidden
    Search 'Search settings' $switch; Click $switch; Check 'settings, now visible' 2 seen
    Click 'Go back'; $null = Wait 'Viewers can also see this code here*'; Check 'sharing a monitor, now visible' 2 seen
    # Whoever was refused is not asked about again in the same share.
    Click 'Stop sharing'; Start-Sleep 3; Pick 'Main monitor*' 'Start sharing'
    Knock; Check 'the question, now visible' 3 seen; Click '*: Refuse'
    if ((Get-Content "$settings\beam\settings.txt") -notcontains 'privacy.showBeamInCapture true') { throw 'the setting was not kept' }
    Click 'Open beam settings'; Search 'Search settings' $switch; Click $switch; Check 'settings, hidden again' 2 hidden
    Click 'Go back'; Click 'Stop sharing'
} finally {
    $others | ForEach-Object { if (!$_.HasExited) { Stop-Process -Id $_.Id } }
    if (!$app.HasExited) { $null = $app.CloseMainWindow(); if (!$app.WaitForExit(7000)) { Stop-Process -Id $app.Id } }
    $shown.Close(); $back.Close(); if ($clip.GetFormats().Count) { [Windows.Forms.Clipboard]::SetDataObject($clip, $true) } else { [Windows.Forms.Clipboard]::Clear() }
    Remove-Item $log, "$log.2" -ErrorAction SilentlyContinue
    Remove-Item -Recurse $settings -ErrorAction SilentlyContinue
}
if ($failed) { throw "$failed screen(s) are not as they should be" }
'Viewers do not see the app, and nothing else is kept from seeing it.'
