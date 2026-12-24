# Proves that no window of the app reaches those who watch a monitor. Run it after a release build of both programs:
#   pwsh -Sta app\hidden.ps1
# It clicks through the app, moves each of its windows over a plain backdrop, and captures only that place. Nothing of
# that is kept. A window that is not hidden goes last, to show that the test would notice. It takes about a minute,
# shares only a window of its own, and puts the text back that was on the clipboard.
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
  [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h, out Box r);
  [DllImport("user32")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int s, uint f);
  [DllImport("user32")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
  public static IntPtr[] Of(uint process) { var all = new List<IntPtr>(); EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); var c = new StringBuilder(99); GetClassNameW(h, c, 99); if (p == process && IsWindowVisible(h) && c.ToString() != "Winit Thread Event Target") all.Add(h); return true; }, IntPtr.Zero); return all.ToArray(); }
  public static string Class(IntPtr h) { var c = new StringBuilder(99); GetClassNameW(h, c, 99); return c.ToString(); }
  public static void Front(IntPtr h, int x, int y, bool move) { SetWindowPos(h, (IntPtr)(-1), x, y, 0, 0, move ? 0x11u : 0x13u); }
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
function Find($name) {
    foreach ($handle in [Win]::Of($app.Id)) {
        $window = $A::FromHandle($handle); $null = $window.FindFirst('Descendants', $everything)
        foreach ($e in $window.FindAll('Descendants', $everything)) { try { if ($e.Current.Name -like $name) { return $e } } catch {} }
    }
}
function Wait($name) { foreach ($i in 1..150) { $e = Find $name; if ($e) { return $e }; Start-Sleep -Milliseconds 100 }; throw "there is no '$name'" }
function Click($name) {
    $e = Wait $name; $p = $null
    foreach ($kind in [Windows.Automation.InvokePattern], [Windows.Automation.SelectionItemPattern]) {
        if ($e.TryGetCurrentPattern($kind::Pattern, [ref]$p)) { if ($p -is [Windows.Automation.InvokePattern]) { $p.Invoke() } else { $p.Select() }; Start-Sleep -Milliseconds 400; return }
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
function Check($screen, $count) {
    $all = [Win]::Of($app.Id)
    if ($all.Count -lt $count) { throw "$screen should have $count windows, and has $($all.Count)" }
    # The controls keep to the video by themselves.
    foreach ($h in $all) { [Win]::Front($h, 140, 140, $all.Count -lt 3) }
    [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 500
    $most = ($all | ForEach-Object { Seen $_ } | Measure-Object -Maximum).Maximum
    if ($most -gt 0) { $script:failed++ }
    '{0,-34} {1} window(s), {2:0.0}% can be seen{3}' -f $screen, $all.Count, $most, $(if ($most -gt 0) { '   FAILED' })
}
if ([Windows.Forms.Clipboard]::GetDataObject().GetFormats().Count -and ![Windows.Forms.Clipboard]::ContainsText()) { throw 'Something else than text is on the clipboard, which this test could not put back.' }
$clip = [Windows.Forms.Clipboard]::GetText()
$area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$back = New-Object Windows.Forms.Form -Property @{ Text = 'backdrop'; FormBorderStyle = 'None'; StartPosition = 'Manual'; Bounds = $area; BackColor = $colour; TopMost = $true; ShowInTaskbar = $false }
$shown = New-Object Windows.Forms.Form -Property @{ Text = 'only a test'; StartPosition = 'Manual'; Bounds = "$($area.Right - 320),$($area.Bottom - 240),300,200"; TopMost = $true }
$back.Show(); [Win]::Front($back.Handle, 0, 0, $false); [Windows.Forms.Application]::DoEvents()
$log = [IO.Path]::GetTempFileName(); $others = @()
$app = Start-Process "$folder\beam-app.exe" -PassThru
try {
    $null = Wait 'Share my screen'; Check 'home' 1
    # A window that the command line can share, and the app too.
    $shown.Show(); [Windows.Forms.Application]::DoEvents()
    $host_ = Start-Process "$folder\beam.exe" '--window', '"only a test"', '--no-ask' -PassThru -WindowStyle Hidden -RedirectStandardOutput $log; $others += $host_
    foreach ($i in 1..100) { Start-Sleep -Milliseconds 200; $found = [regex]::Match("$(Get-Content -Raw $log)", 'Code: ([a-z-]+)'); if ($found.Success) { break } }
    $edit = (Wait 'Code from your friend').GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern); $edit.SetValue($found.Groups[1].Value); Start-Sleep -Milliseconds 300
    Check 'home with a code' 1
    Click 'Watch with this code'
    foreach ($i in 1..150) { $video = [Win]::Of($app.Id) | Where-Object { [Win]::Class($_) -eq 'beam' }; if ($video) { break }; Start-Sleep -Milliseconds 100 }
    Start-Sleep -Milliseconds 700; $null = [Win]::PostMessageW($video, 0x200, 0, 0x640064); Start-Sleep -Milliseconds 200
    Check 'watching, with the controls' 3
    Click 'Stop watching'
    Click 'Share my screen'; $null = Wait 'only a test'; Start-Sleep 2; Check 'picker with previews' 1
    Click 'only a test'; Click 'Share'; $null = Wait 'Copy code'; Check 'sharing with the code' 1
    $lines = foreach ($e in $A::FromHandle(([Win]::Of($app.Id))[0]).FindAll('Descendants', $everything)) { $n = $e.Current.Name; if ($n -match '^Copy') { break }; if ($n -cmatch '^[a-z]+(-[a-z]*)*$' -and $n -ne 'beam') { $n } }
    $others += Start-Process "$folder\beam.exe" (-join $lines) -PassThru -WindowStyle Hidden -RedirectStandardOutput "$log.2"
    $null = Wait 'Let in'; Check 'the question' 2
    Start-Sleep 1; Click 'Refuse'; Click 'Pause'; Check 'paused' 1
    Click 'Stop sharing'
    [Win]::Front($shown.Handle, 0, 0, $false); [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 500
    $seen = Seen $shown.Handle
    '{0,-34} {1:0.0}% can be seen, as it should' -f 'a window that is not hidden', $seen
    if ($seen -lt 50) { throw 'the test sees nothing at all' }
} finally {
    $others | ForEach-Object { if (!$_.HasExited) { Stop-Process -Id $_.Id } }
    if (!$app.HasExited) { $null = $app.CloseMainWindow(); if (!$app.WaitForExit(7000)) { Stop-Process -Id $app.Id } }
    $shown.Close(); $back.Close(); if ($clip) { [Windows.Forms.Clipboard]::SetText($clip) } else { [Windows.Forms.Clipboard]::Clear() }
    Remove-Item $log, "$log.2" -ErrorAction SilentlyContinue
}
if ($failed) { throw "$failed screen(s) can be seen" }
'Nobody sees the app.'
