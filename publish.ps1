# Publishes the version in app\Cargo.toml, so that everybody's beam offers it: tests it on this PC, has GitHub build it,
# signs what comes back, and makes it public. The key for that lies only on this PC. On GitHub, whoever takes over the
# account could use it.
#
# Before: raise the version in app\Cargo.toml, say what is new in CHANGES.md, commit, push, and wait for the checks.
param(
    # Makes the key, once. A second one would cut off every beam that is already out there.
    [switch]$NewKey,
    # Goes on with a version whose tag is on GitHub already, after something broke off.
    [switch]$Again
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$repo = 'BENBRIKMouad/beam'
$keys = "$HOME\.beam-release"
function Invoke-Sign { $input | cargo run --quiet --release --locked --example sign -- @args; if ($LASTEXITCODE) { throw 'the signature failed' } }

if ($NewKey) {
    if (Test-Path "$keys\key.txt") { throw "there is a key already, in $keys" }
    $secret, $public = Invoke-Sign new
    New-Item -ItemType Directory -Force $keys | Out-Null
    # Windows encrypts it for this user on this PC.
    ConvertTo-SecureString $secret -AsPlainText -Force | ConvertFrom-SecureString | Set-Content "$keys\key.txt"
    Set-Content "$keys\BACKUP, move me to a safe place.txt" @(
        'The key that signs new versions of beam. Whoever has it can make every beam install what they like.'
        'Keep it in a password manager or on a USB stick, and delete this file here.'
        'If it is lost along with this PC, installed versions cannot update by themselves any more.'
        "To use it on another PC: `$k = Read-Host -AsSecureString; ConvertFrom-SecureString `$k | Set-Content `"`$HOME\.beam-release\key.txt`""
        ''
        $secret
    )
    Set-Content src\release-key.txt $public
    "The key is in $keys, and its public half in src\release-key.txt. Move the backup to a safe place."
    return
}

$version = [regex]::Match((Get-Content -Raw app\Cargo.toml), '(?m)^version = "(.+)"').Groups[1].Value
$tag = "v$version"
if (-not (Test-Path "$keys\key.txt")) { throw "the key is not on this PC. It belongs into $keys\key.txt" }
# Only looks whether it is there. Any program of this user could read it, and sign versions for everybody.
if (Test-Path "$keys\BACKUP*") {
    throw "the backup of the key still lies in plain text in $keys. Move it to a password manager or a USB stick first"
}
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
    git tag $tag
    git -c credential.helper= -c credential.helper='!gh auth git-credential' push --quiet origin "refs/tags/$tag"
    if ($LASTEXITCODE) { throw 'could not push the tag' }
}
elseif ((git rev-parse "$tag^{commit}") -ne $commit) { throw "$tag is another commit" }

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

Get-Content "$keys\key.txt" | ConvertTo-SecureString | ConvertFrom-SecureString -AsPlainText |
    Invoke-Sign $version "$out\$name" | Set-Content "$out\beam-update.txt"
if ((Invoke-Sign check "$out\beam-update.txt" "$out\$name") -ne $version) { throw 'beam would not take this' }
gh release upload $tag "$out\$name" "$out\$name.sha256" "$out\beam-update.txt" --clobber -R $repo
if ($LASTEXITCODE) { throw 'could not upload it' }
gh release edit $tag --draft=false --latest -R $repo
if ($LASTEXITCODE) { throw 'could not publish it' }
"Version $version is out"
