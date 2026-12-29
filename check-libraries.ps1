# Looks for known security holes in the Rust libraries of Cargo.lock. It fetches the whole RustSec
# database and compares here, so nobody learns which libraries are in use.
param(
    [string]$LockFile = "$PSScriptRoot\Cargo.lock",
    # Without a connection, go on with the last database, or with none.
    [switch]$AllowOffline
)
$ErrorActionPreference = 'Stop'

# Below, at or above 0 when version $a comes before, with or after $b. Not with [semver], because some
# crates have the date and time in their version, and that number is too big for it.
function Compare-Version([string]$a, [string]$b) {
    $x, $y = foreach ($version in $a, $b) {
        if ($version -notmatch '^(\d+\.\d+\.\d+)(-(?<pre>[0-9A-Za-z.-]+))?(\+[0-9A-Za-z.-]+)?$') { throw "cannot read the version '$version'" }
        @{ numbers = [bigint[]]$Matches[1].Split('.'); pre = @(if ($Matches.pre) { $Matches.pre.Split('.') }) }
    }
    foreach ($i in 0..2) {
        if ($x.numbers[$i] -ne $y.numbers[$i]) { return $x.numbers[$i].CompareTo($y.numbers[$i]) }
    }
    # A pre-release comes before the version itself.
    if (-not $x.pre -or -not $y.pre) { return [int](-not $x.pre) - [int](-not $y.pre) }
    for ($i = 0; $i -lt $x.pre.Count -and $i -lt $y.pre.Count; $i++) {
        $one, $two = $x.pre[$i], $y.pre[$i]
        $numeric = ($one -match '^\d+$'), ($two -match '^\d+$')
        $order = if ($numeric[0] -and $numeric[1]) { ([bigint]$one).CompareTo([bigint]$two) }
        elseif ($numeric[0] -or $numeric[1]) { [int]$numeric[1] - [int]$numeric[0] }
        else { [string]::CompareOrdinal($one, $two) }
        if ($order) { return $order }
    }
    $x.pre.Count - $y.pre.Count
}

# Whether a version meets a requirement such as ">= 1.2.3, < 2". Pre-releases go by their plain order,
# so 2.0.0-rc.1 meets ">= 1.2.3". But they never count as the version before: 2.0.0-rc.1 may well have
# the hole that came with 2.0.0, so it does not meet "< 2.0.0" or "^1.2.3".
function Test-Requirement([string]$version, [string]$requirement) {
    foreach ($part in $requirement.Split(',').Trim()) {
        if ($part -eq '*') { continue }
        if ($part -notmatch '^(?<op>\^|~|>=|<=|>|<|=)?\s*(?<major>\d+)(\.(?<minor>\d+)(\.(?<patch>\d+)(-(?<pre>[0-9A-Za-z.-]+))?(\+[0-9A-Za-z.-]+)?)?)?(\.\*)*$') {
            throw "cannot read the version requirement '$requirement'"
        }
        $major, $minor, $patch = [bigint]$Matches.major, [bigint]$Matches.minor, [bigint]$Matches.patch
        $hasMinor, $hasPatch = $Matches.ContainsKey('minor'), $Matches.ContainsKey('patch')
        $op = if ($Matches.op) { $Matches.op } elseif ($part.EndsWith('*')) { '=' } else { '^' }
        $from = "$major.$minor.$patch" + $(if ($Matches.pre) { "-$($Matches.pre)" })
        # "-0" is the lowest pre-release.
        $below = if ($Matches.pre) { $from } else { "$from-0" }
        # The first version after all those that a short one such as "1.2" stands for.
        $after = if ($hasMinor) { "$major.$($minor + 1).0" } else { "$($major + 1).0.0" }
        # "^" goes up to the next change of the first number that is not 0.
        $next = if (-not $major.IsZero -or -not $hasMinor) { "$($major + 1).0.0" }
        elseif (-not $minor.IsZero -or -not $hasPatch) { "0.$($minor + 1).0" }
        else { "0.0.$($patch + 1)" }
        $order = Compare-Version $version $from
        $meets = switch ($op) {
            '>=' { $order -ge 0 }
            '<' { (Compare-Version $version $below) -lt 0 }
            '>' { if ($hasPatch) { $order -gt 0 } else { (Compare-Version $version $after) -ge 0 } }
            '<=' { if ($hasPatch) { $order -le 0 } else { (Compare-Version $version "$after-0") -lt 0 } }
            '=' { if ($hasPatch) { $order -eq 0 } else { $order -ge 0 -and (Compare-Version $version "$after-0") -lt 0 } }
            '~' { $order -ge 0 -and (Compare-Version $version "$after-0") -lt 0 }
            '^' { $order -ge 0 -and (Compare-Version $version "$next-0") -lt 0 }
        }
        if (-not $meets) { return $false }
    }
    $true
}
# The TOML at the top of an advisory, as far as it is needed here.
function Read-Advisory($file) {
    $text = Get-Content -Raw -LiteralPath $file
    if ($text -notmatch '(?s)^\s*```toml\r?\n(?<toml>.*?)\r?\n```(?<rest>.*)') { throw "cannot read the advisory $file" }
    $toml, $rest = $Matches.toml, $Matches.rest
    $advisory = @{ title = [regex]::Match($rest, '(?m)^#\s+(.+?)\s*$').Groups[1].Value }
    foreach ($key in 'id', 'package', 'informational', 'withdrawn') {
        $advisory[$key] = [regex]::Match($toml, "(?m)^$key\s*=\s*[`"'](.*?)[`"']").Groups[1].Value
    }
    foreach ($key in 'patched', 'unaffected') {
        $list = [regex]::Match($toml, "(?ms)^$key\s*=\s*\[(.*?)\]")
        if (-not $list.Success -and ($key -eq 'patched' -or $toml -match "(?m)^$key\b")) { throw "cannot read '$key' in the advisory $file" }
        $advisory[$key] = @([regex]::Matches($list.Groups[1].Value, "[`"'](.*?)[`"']") | ForEach-Object { $_.Groups[1].Value })
    }
    if (-not $advisory.id -or -not $advisory.package) { throw "cannot read the advisory $file" }
    $advisory
}

$database = "$PSScriptRoot\target\advisory-db"
# Without the helper and the prompt, git has no password to send and does not ask for one.
$prompt = $env:GIT_TERMINAL_PROMPT
$env:GIT_TERMINAL_PROMPT = '0'
if (Test-Path "$database\.git") {
    # The folders are named, because git would otherwise look further up when this one is damaged, and
    # reset beam itself.
    $there = "--git-dir=$database\.git", "--work-tree=$database"
    git @there -c credential.helper= fetch --quiet --depth 1 origin HEAD
    if (-not $LASTEXITCODE) { git @there reset --quiet --hard FETCH_HEAD }
} else {
    git -c credential.helper= clone --quiet --depth 1 https://github.com/rustsec/advisory-db $database
}
$failed = $LASTEXITCODE
$env:GIT_TERMINAL_PROMPT = $prompt
if (-not $failed) {
    "The list of known security holes is up to date"
} elseif (-not $AllowOffline) {
    throw 'could not fetch the list of known security holes from github.com/rustsec/advisory-db. Try again later, delete target\advisory-db if it is damaged, or go on without it with -AllowOffline'
} elseif (Test-Path $database) {
    Write-Warning 'Could not fetch the list of known security holes. Using the last one.'
} else {
    Write-Warning 'Could not fetch the list of known security holes. The libraries were NOT checked.'
    return
}

# Packages without a source are our own, except for iroh and femtovg in the folder vendor.
$libraries = @((Get-Content -Raw -LiteralPath $LockFile) -split '(?m)^\[\[package\]\]\s*$' | ForEach-Object {
        $foreign = $_ -match '(?m)^source = '
        if ($_ -match '(?m)^name = "(.+)"' -and ($foreign -or $Matches[1] -in 'iroh', 'femtovg')) {
            $name = $Matches[1]
            if ($_ -notmatch '(?m)^version = "(.+)"') { throw "$name has no version in $LockFile" }
            @{ name = $name; version = $Matches[1] }
        }
    })
if (-not $libraries) { throw "found no libraries in $LockFile" }

# The list also has the libraries for Linux and macOS, which never get into beam. A hole in one of those is shown, but
# stops nothing.
$manifest = Join-Path (Split-Path (Resolve-Path -LiteralPath $LockFile)) 'Cargo.toml'
$ours = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc --manifest-path $manifest
if ($LASTEXITCODE) { throw 'could not find out which libraries are for Windows' }
$windows = [Collections.Generic.HashSet[string]]::new()
($ours | ConvertFrom-Json).packages | ForEach-Object { [void]$windows.Add("$($_.name) $($_.version)") }
$inside = @($libraries | Where-Object { $windows.Contains("$($_.name) $($_.version)") }).Count
if (-not $inside) { throw 'found no libraries for Windows' }

if (-not (Test-Path "$database\crates\*\RUSTSEC-*.md")) { throw "there are no advisories in $database" }
$holes = 0
$known = 0
foreach ($group in $libraries | Group-Object { $_.name }) {
    $folder = "$database\crates\$($group.Name)"
    foreach ($file in Get-ChildItem $folder -Filter RUSTSEC-*.md -ErrorAction Ignore) {
        $advisory = Read-Advisory $file.FullName
        $known++
        if ($advisory.withdrawn) { continue }
        foreach ($library in $group.Group) {
            $fine = $advisory.patched + $advisory.unaffected | Where-Object { Test-Requirement $library.version $_ }
            if ($fine) { continue }
            $kind = if ($advisory.informational) { $advisory.informational }
            elseif ($windows.Contains("$($library.name) $($library.version)")) { $holes++; 'SECURITY HOLE' }
            else { 'security hole, but not on Windows' }
            "$($kind): $($library.name) $($library.version), $($advisory.id): $($advisory.title)"
            if (-not $advisory.informational) { "  fixed in: $(if ($advisory.patched) { $advisory.patched -join ' or ' } else { 'no version yet' })" }
        }
    }
}
if ($holes) { throw "known security holes in the libraries: $holes, listed above. Update them with cargo update, then build again" }
"No known security holes in the $inside libraries for Windows (looked at $known advisories about all $($libraries.Count))"
