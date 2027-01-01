# Builds beam.exe of an older commit, once, and says where it is. To compare a change with the version before it:
#     $old = .\old-version.ps1 (git merge-base main HEAD)
#     & $old bench --link wifi --size 3440x1440 --fps 120 --seconds 20
# Everything lies in target\versions of the main folder, so all worktrees share it. Only beam itself is built for each commit:
# the libraries stay from the last time. To get rid of it: git worktree remove --force target\versions\source, then delete target\versions.
param(
    # A commit, a branch or a tag.
    [Parameter(Mandatory)][string]$Commit
)
$ErrorActionPreference = 'Stop'

$sha = git -C $PSScriptRoot rev-parse --verify --quiet "$Commit^{commit}"
if ($LASTEXITCODE) { throw "there is no commit $Commit" }
$main = Split-Path (git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir)
$place = "$main\target\versions"
$out = "$place\$($sha.Substring(0, 12))"
if (Test-Path "$out\beam.exe") { return "$out\beam.exe" }

# One at a time, because they share the source and the libraries. A second one waits.
$turn = [Threading.Mutex]::new($false, 'beam-old-version')
try { [void]$turn.WaitOne() } catch [Threading.AbandonedMutexException] { }
$names = 'CARGO_TARGET_DIR', 'FFMPEG_DIR', 'GSTREAMER_DIR', 'LIBCLANG_PATH', 'SYSTEM_DEPS_GLIB_2_0_SEARCH_NATIVE'
$before = @($names | ForEach-Object { [Environment]::GetEnvironmentVariable($_) })
try {
    if (Test-Path "$out\beam.exe") { return "$out\beam.exe" }
    $source = "$place\source"
    # Git changes only the files that differ, and Cargo builds only what changed.
    if (Test-Path "$source\.git") { git -C $source checkout --quiet --force --detach $sha }
    else { git -C $main worktree add --quiet --force --detach $source $sha }
    if ($LASTEXITCODE) { throw "could not get the source of $Commit" }
    # An old version may need another FFmpeg or GStreamer than the one that is here, and then this stops.
    foreach ($library in 'ffmpeg', 'gstreamer') {
        if (Test-Path "$source\get-$library.ps1") { & "$source\get-$library.ps1" -Check -Folder "$main\third_party\$library" | Out-Null }
    }
    $env:FFMPEG_DIR = "$main\third_party\ffmpeg"
    $env:GSTREAMER_DIR = "$main\third_party\gstreamer"
    $env:SYSTEM_DEPS_GLIB_2_0_SEARCH_NATIVE = "$main\third_party\gstreamer\lib"
    if (-not $env:LIBCLANG_PATH) { $env:LIBCLANG_PATH = "$main\third_party\clang\clang\native" }
    $env:CARGO_TARGET_DIR = "$place\build"
    # From in there, because Cargo takes its settings from the folder it runs in.
    Push-Location $source
    try { cargo build --release --locked --bin beam | Out-Host } finally { Pop-Location }
    if ($LASTEXITCODE) { throw "$Commit does not build" }
    # Under another name first, so that a half-finished copy never looks ready.
    $new = "$out.new"
    if (Test-Path $new) { Remove-Item -Recurse $new }
    New-Item -ItemType Directory $new | Out-Null
    Copy-Item "$place\build\release\beam.exe", "$place\build\release\*.dll" $new
    Move-Item $new $out
    "$out\beam.exe"
}
finally {
    for ($i = 0; $i -lt $names.Count; $i++) { Set-Item "Env:$($names[$i])" $before[$i] }
    $turn.ReleaseMutex()
}
