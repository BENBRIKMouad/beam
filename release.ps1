# Builds target\beam-<version>.zip: everything a friend needs, with the licences that have to go along.
param(
    # Without a connection, build even though the libraries cannot be checked for new security holes.
    [switch]$AllowOffline
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
.\get-ffmpeg.ps1 -Check
.\check-libraries.ps1 -AllowOffline:$AllowOffline
# The compiler writes the paths of source files into the program, and those hold the name of whoever
# built it. Shorten them, and make sure that it worked.
$flags = @(
    "--remap-path-prefix=$PSScriptRoot=beam"
    "--remap-path-prefix=$(if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" })=cargo"
    "--remap-path-prefix=$(rustc --print sysroot)=rust"
    '-Clink-arg=/PDBALTPATH:%_PDB%'
)
cargo build --release --locked --config "target.x86_64-pc-windows-msvc.rustflags=[$(($flags | ForEach-Object { "'$_'" }) -join ', ')]"
if ($LASTEXITCODE) { throw 'the build failed' }
$bytes = [IO.File]::ReadAllBytes("$PSScriptRoot\target\release\beam.exe")
foreach ($encoding in [Text.Encoding]::Latin1, [Text.Encoding]::Unicode) {
    if ($encoding.GetString($bytes).Contains($env:USERNAME, 'OrdinalIgnoreCase')) { throw 'beam.exe contains your user name' }
}

$meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
$beam = $meta.packages | Where-Object name -EQ 'beam'
$version = $beam.version
# Only what beam itself needs. The app in the same workspace has more.
$needs = @{}
$meta.resolve.nodes | ForEach-Object { $needs[$_.id] = $_.dependencies }
$used = [Collections.Generic.HashSet[string]]::new()
$next = [Collections.Generic.Stack[string]]::new()
$next.Push($beam.id)
while ($next.Count) {
    $id = $next.Pop()
    if ($used.Add($id)) { $needs[$id] | ForEach-Object { $next.Push($_) } }
}
$out = "target\beam-$version"
if (Test-Path $out) { Remove-Item -Recurse $out }
New-Item -ItemType Directory $out | Out-Null
# The DLLs come from the folder that was checked. Those in target\release can be older, because Cargo
# does not notice when the folder is swapped.
$dlls = 'avcodec', 'avutil', 'swresample' | ForEach-Object { "third_party\ffmpeg\bin\$_-*.dll" }
Copy-Item (@('target\release\beam.exe') + $dlls) $out
Copy-Item README.md, licences\* $out
Copy-Item third_party\ffmpeg\LICENSE.txt "$out\LGPL-3.0.txt"

# The text of every licence, once, with the crates it covers.
$texts = [ordered]@{}
foreach ($package in $meta.packages | Where-Object { $used.Contains($_.id) -and $_.name -ne 'beam' } | Sort-Object name) {
    $name = "$($package.name) $($package.version) ($($package.license))"
    $files = Get-ChildItem (Split-Path $package.manifest_path) -File | Where-Object Name -Match '^(licen[sc]e|copying|notice|unlicense)'
    $found = if ($files) { $files | ForEach-Object { (Get-Content -Raw $_).Trim() } } else { "The package has no licence file of its own. It is used under the licence named above; the text of Apache-2.0 is in this file.`nSource: https://crates.io/crates/$($package.name)/$($package.version)" }
    foreach ($text in $found) { $texts[$text] = @($texts[$text]) + $name | Where-Object { $_ } }
}
$texts.GetEnumerator() | ForEach-Object { "$($_.Value -join "`n")`n`n$($_.Key)`n`n$('-' * 80)`n" } |
    Set-Content "$out\LICENSES-Rust.txt"

$zip = "$out.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive "$out\*" $zip
$sum = "$((Get-FileHash $zip).Hash.ToLower())  $(Split-Path -Leaf $zip)"
Set-Content "$zip.sha256" "$sum`n" -NoNewline
Get-Item $zip | Select-Object FullName, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } } | Format-List
"SHA-256: $sum"
