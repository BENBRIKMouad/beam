# Makes a worktree that can build right away, and says where it is:
#   .\new-worktree.ps1 my-branch                 a new branch that starts from here
#   .\new-worktree.ps1 my-branch origin/main     or from somewhere else
# It brings FFmpeg and GStreamer along, and the libraries that are built here already. A worktree without them builds all
# of the about 460 crates again, and its first build takes twice as long. Not while a build runs in the main folder: it
# could copy half a file. When you are done: git worktree remove <folder>
param(
    [Parameter(Mandatory)][string]$Branch,
    [string]$From = 'HEAD',
    [string]$Folder,
    # Also the libraries for release builds. Each kind takes about 6 GB.
    [switch]$Release
)
$ErrorActionPreference = 'Stop'
# The first worktree is the main one, wherever this is called from.
$main = (git -C $PSScriptRoot worktree list --porcelain | Select-Object -First 1) -replace '^worktree '
if (-not $Folder) { $Folder = Join-Path (Split-Path (Split-Path $main)) "worktrees\$(Split-Path -Leaf $main)\$($Branch -replace '[\\/]', '-')" }
git -C $PSScriptRoot worktree add -b $Branch $Folder $From
if ($LASTEXITCODE) { throw 'git could not make the worktree' }

# With /COPY:DAT the files keep their time, by which Cargo sees that they are finished.
function Copy-Folder($from, $to, [string[]]$without) {
    if (-not (Test-Path $from)) { return }
    robocopy $from $to /E /COPY:DAT /DCOPY:DAT /MT:16 /R:1 /W:1 /NFL /NDL /NJH /NJS /NP /XD @without | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "could not copy $from" }
}
Copy-Folder "$main\third_party" "$Folder\third_party" @('ffmpeg.new-*', 'gstreamer.new-*', 'clang.new-*')
# Only libraries from crates.io. Our own crates and those in the folder vendor may differ here, and Cargo could take those
# of another worktree for finished.
$own = @('beam*') + (Get-ChildItem "$main\vendor", "$Folder\vendor" -Directory -ErrorAction Ignore).Name | Sort-Object -Unique
foreach ($kind in @('debug') + @(if ($Release) { 'release' })) {
    $names = Get-ChildItem "$main\target\$kind\build" -Directory -ErrorAction Ignore | Where-Object { $name = $_.Name; $own | Where-Object { $name -like $_ } }
    Copy-Folder "$main\target\$kind\build" "$Folder\target\$kind\build" @($names.FullName)
}
$global:LASTEXITCODE = 0
(Resolve-Path $Folder).Path
