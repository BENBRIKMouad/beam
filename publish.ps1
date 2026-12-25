# Publishes the version in app\Cargo.toml, so that everybody's beam offers it: tests it on this PC, has GitHub build it,
# signs what comes back, and makes it public. The key for that lies only on this PC. On GitHub, whoever takes over the
# account could use it. A spare key lies somewhere else, see "The two keys" in GUIDE.md.
#
# Before: raise the version in app\Cargo.toml, say what is new in CHANGES.md, commit, push, and wait for the checks.
param(
    # Makes the key, once. A second one would cut off every beam that is already out there.
    [switch]$NewKey,
    # Makes the spare key and writes it straight to a USB stick: .\publish.ps1 -NewSpare E:\
    [switch]$NewSpare,
    # Without a stick at hand: .\publish.ps1 -NewSpare -Here lays it into a folder on this PC, to be moved away at once.
    [switch]$Here,
    # Says which key a saved one is, and so whether it can still be read: .\publish.ps1 -CheckKey "E:\the file.txt"
    # Without a file it asks for the key, and does not show it.
    [switch]$CheckKey,
    # The key is lost or stolen. The spare takes its place: .\publish.ps1 -UseSpare "E:\the file.txt"
    [switch]$UseSpare,
    # The folder or the file for one of these.
    [Parameter(Position = 0)][string]$Place,
    # Goes on with a version whose tag is on GitHub already, after something broke off.
    [switch]$Again
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$repo = 'BENBRIKMouad/beam'
$keys = "$HOME\.beam-release"
$waiting = "$HOME\beam-spare-key"
function Invoke-Sign { $input | cargo run --quiet --release --locked --example sign -- @args; if ($LASTEXITCODE) { throw 'the signature failed' } }

# The public halves, which are built into beam.
$known = 'src\release-key.txt', 'src\release-key-spare.txt'
function Get-Known { foreach ($file in $known) { "$(Get-Content -Raw $file -ErrorAction Ignore)".Trim() } }
# Nothing in here ever prints a secret half.
function Get-Saved($file) {
    $text = if ($file) { Get-Content -Raw -LiteralPath $file } else { Read-Host 'Paste the key, it is not shown' -MaskInput }
    $found = [regex]::Matches($text, '(?<![0-9a-f])[0-9a-f]{64}(?![0-9a-f])')
    if ($found.Count -ne 1) { throw 'there is no key in that, or more than one' }
    $found[0].Value
}
function Save-Key($secret) {
    New-Item -ItemType Directory -Force $keys | Out-Null
    # Windows encrypts it for this user on this PC.
    ConvertTo-SecureString $secret -AsPlainText -Force | ConvertFrom-SecureString | Set-Content "$keys\key.txt"
}
function Read-Key { Get-Content "$keys\key.txt" | ConvertTo-SecureString | ConvertFrom-SecureString -AsPlainText }

# A PC that somebody has added to the repo could build something else than what is in it.
function Confirm-NoRunner {
    $runners = gh api "repos/$repo/actions/runners" --jq '.total_count'
    if ($LASTEXITCODE) { throw 'could not see whether GitHub builds on its own PCs' }
    if ($runners -ne '0') { throw "the repo has $runners self-hosted runners. Remove them first: gh api repos/$repo/actions/runners" }
}

if ($NewKey) {
    if (Test-Path "$keys\key.txt") { throw "there is a key already, in $keys" }
    if ((Get-Known)[0]) { throw 'beam knows a key already. Bring that one back from its backup, or put the spare in its place with -UseSpare' }
    $secret, $public = Invoke-Sign new
    Save-Key $secret
    Set-Content "$keys\BACKUP, move me to a safe place.txt" @(
        'The key that signs new versions of beam. Whoever has it can make every beam install what they like.'
        'Keep it in a password manager or on a USB stick, and delete this file here.'
        'If it is lost along with this PC, installed versions cannot update by themselves any more.'
        "To use it on another PC: `$k = Read-Host -AsSecureString; ConvertFrom-SecureString `$k | Set-Content `"`$HOME\.beam-release\key.txt`""
        ''
        $secret
    )
    Set-Content $known[0] $public
    "The key is in $keys, and its public half in $($known[0]). Move the backup to a safe place."
    return
}

if ($NewSpare) {
    if ($Here) { $Place = (New-Item -ItemType Directory -Force $waiting).FullName }
    if (-not $Place) { $Place = Read-Host 'Where to? A USB stick, for example E:\' }
    if (-not (Test-Path -LiteralPath $Place -PathType Container)) { throw "there is no folder $Place" }
    $folder = (Get-Item -LiteralPath $Place).FullName
    # A spare on the same PC would be stolen or lost together with the first key.
    foreach ($own in $HOME, $PSScriptRoot, $env:SystemRoot) {
        if (-not $Here -and (Split-Path -Qualifier $own) -eq [IO.Path]::GetPathRoot($folder).TrimEnd('\')) { throw 'that is on this PC. Take a USB stick, or -Here if there is none' }
    }
    if (Test-Path "$folder\BACKUP, move me*") { throw 'the backup of the first key lies there. Take another place, so that both cannot be lost at once' }
    if ((Get-Known)[1] -and (Read-Host 'There is a spare already. A new one takes its place in the next version. Type yes to go on') -ne 'yes') { return }
    $file = Join-Path $folder "beam SPARE signing key, $(Get-Date -Format 'yyyy-MM-dd HHmm').txt"
    $secret, $public = Invoke-Sign new
    $text = @(
        'The SPARE key that signs new versions of beam. Whoever has it can make every beam install what they like.'
        'Keep it offline, and not in the same place as the backup of the first key. Show it to nobody.'
        'It is needed only when the first key is lost or stolen. Then, in the folder with the source of beam:'
        '    .\publish.ps1 -UseSpare "this file"'
        'GUIDE.md says the rest, under "The two keys". To see whether this file still works:'
        '    .\publish.ps1 -CheckKey "this file"'
        ''
        $secret
        ''
    ) -join "`r`n"
    # Never over another file, and not only into the memory of Windows.
    $out = [IO.FileStream]::new($file, 'CreateNew', 'Write', 'None', 4096, 'WriteThrough')
    try {
        try { $out.Write([Text.Encoding]::ASCII.GetBytes($text)); $out.Flush($true) } finally { $out.Dispose() }
        if ((Get-Saved $file | Invoke-Sign public) -ne $public) { throw 'what came back is not what was written' }
    }
    catch {
        Remove-Item -LiteralPath $file -ErrorAction Ignore
        throw "the spare could not be saved, and nothing has changed: $_"
    }
    Set-Content $known[1] $public
    if ($Here) { return "The spare is in $file, and could be read back. Move it to a safe place: nothing is published while it lies there." }
    "The spare is in $file, and could be read back. Only its public half is on this PC, in $($known[1])."
    "Now take the stick out, put it in again, and run: .\publish.ps1 -CheckKey `"$file`""
    return
}

if ($CheckKey) {
    $public = Get-Saved $Place | Invoke-Sign public
    switch ([array]::IndexOf([string[]](Get-Known), $public)) {
        0 { 'This is the first key, and it works' }
        1 { 'This is the spare key, and it works' }
        default { throw 'this is a key, but not one that beam knows' }
    }
    return
}

if ($UseSpare) {
    if (Test-Path "$keys\key.txt") { throw "the old key is still in $keys. Delete key.txt there if it was stolen, and only then go on" }
    $spare = (Get-Known)[1]
    if (-not $spare) { throw 'beam knows no spare' }
    if (-not $Place) { $Place = Read-Host 'Where is the file with the spare?' }
    $secret = Get-Saved $Place
    if (($secret | Invoke-Sign public) -ne $spare) { throw 'this is not the spare that beam knows' }
    Save-Key $secret
    Set-Content $known[0] $spare
    Set-Content $known[1] ''
    'The spare is the key now, and the next version does not know the old one any more.'
    'Make a new spare with .\publish.ps1 -NewSpare, then raise the version and publish it as always.'
    return
}

$version = [regex]::Match((Get-Content -Raw app\Cargo.toml), '(?m)^version = "(.+)"').Groups[1].Value
$tag = "v$version"
if (-not (Test-Path "$keys\key.txt")) { throw "the key is not on this PC. It belongs into $keys\key.txt" }
# Only looks whether it is there. Any program of this user could read it, and sign versions for everybody.
if (Test-Path "$keys\BACKUP*") {
    throw "the backup of the key still lies in plain text in $keys. Move it to a password manager or a USB stick first"
}
if (Test-Path "$waiting\*") { throw "the spare key still lies in plain text in $waiting. Move it to a USB stick or a password manager first" }
$first, $spare = Get-Known
if (-not $spare) { throw 'there is no spare key yet. Make one with .\publish.ps1 -NewSpare' }
if ((Read-Key | Invoke-Sign public) -ne $first) { throw "the key in $keys is not the one that beam knows" }
$commit = git rev-parse HEAD
if (-not $Again) {
    if (git status --porcelain --untracked-files=no) { throw 'there are changes that are not committed' }
    git fetch --quiet origin
    if ($commit -ne (git rev-parse origin/main)) { throw 'this is not what is on main at GitHub. Push first' }
    if (git ls-remote --tags origin $tag) { throw "$tag is there already. Raise the version, or go on with -Again" }
    $checks = gh run list -R $repo --workflow check.yml --commit $commit --json conclusion --jq '.[0].conclusion'
    if ($checks -ne 'success') { throw "the checks on GitHub have not passed for this commit: $checks" }
    # GitHub has no graphics card, so what needs one is tested here.
    cargo test --workspace --locked
    if ($LASTEXITCODE) { throw 'the tests failed' }
    Confirm-NoRunner
    git tag $tag
    git -c credential.helper= -c credential.helper='!gh auth git-credential' push --quiet origin "refs/tags/$tag"
    if ($LASTEXITCODE) { throw 'could not push the tag' }
}
elseif ((git rev-parse "$tag^{commit}") -ne $commit) { throw "$tag is another commit" }

Confirm-NoRunner
"Waiting for GitHub to build $tag"
$run = foreach ($try in 1..30) {
    # Only what the tag has started. Whoever took over the account could start others for the same commit.
    $id = gh run list -R $repo --workflow release.yml --event push --branch $tag --commit $commit --json databaseId --jq '.[0].databaseId'
    if ($id) { $id; break }
    Start-Sleep 4
}
if (-not $run) { throw 'GitHub has not begun to build it' }
gh run watch $run -R $repo --exit-status --interval 15 | Out-Null
if ($LASTEXITCODE) { throw "the build failed: gh run view $run --log-failed" }

$out = "$PSScriptRoot\target\publish-$version"
if (Test-Path $out) { Remove-Item -Recurse $out }
$name = "beam-app-$version.zip"
# From the run itself, and not from the draft, which more people could have changed.
gh run download $run -R $repo -n beam -D $out
if ($LASTEXITCODE) { throw 'could not get the zip' }
$sum = (Get-FileHash "$out\$name").Hash.ToLower()
if ((Get-Content -Raw "$out\$name.sha256") -notmatch "^$sum  ") { throw 'the zip does not match its checksum' }
Expand-Archive "$out\$name" "$out\look"
$asked = Start-Process "$out\look\beam-app.exe" '--version' -PassThru -Wait -RedirectStandardOutput "$out\version.txt"
$there = "$(Get-Content -Raw "$out\version.txt")".Trim()
if ($asked.ExitCode -or $there -ne "beam-app $version") { throw "the zip holds '$there'" }
# Starts, finds its libraries, and draws a page.
$look = Start-Process "$out\look\beam-app.exe" '--demo', 'home', '--picture', "$out\home.png" -PassThru -WorkingDirectory $out
if (-not $look.WaitForExit(30000)) { Stop-Process -Id $look.Id }
if (-not (Test-Path "$out\home.png")) { throw 'the app in the zip does not start' }

Read-Key | Invoke-Sign $version "$out\$name" | Set-Content "$out\beam-update.txt"
if ((Invoke-Sign check "$out\beam-update.txt" "$out\$name") -ne $version) { throw 'beam would not take this' }
gh release upload $tag "$out\$name" "$out\$name.sha256" "$out\beam-update.txt" --clobber -R $repo
if ($LASTEXITCODE) { throw 'could not upload it' }
gh release edit $tag --draft=false --latest -R $repo
if ($LASTEXITCODE) { throw 'could not publish it' }
# Whoever took over the account could have changed it before it was public.
$back = "Take it back: gh release edit $tag --draft=true -R $repo"
gh release download $tag -R $repo -p $name -D "$out\public"
if ($LASTEXITCODE) { throw "the version is public, but its zip could not be checked. Look at it, or: $back" }
if ((Get-FileHash "$out\public\$name").Hash -ne $sum) { throw "the zip that is public is not the one that was signed. $back" }
"Version $version is out"
