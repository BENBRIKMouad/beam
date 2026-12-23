# Builds target\beam-<version>.zip: everything a friend needs, with the licences that have to go along.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
cargo build --release --locked
if ($LASTEXITCODE) { throw 'the build failed' }

$meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
$version = ($meta.packages | Where-Object name -EQ 'beam').version
$out = "target\beam-$version"
if (Test-Path $out) { Remove-Item -Recurse $out }
New-Item -ItemType Directory $out | Out-Null
Copy-Item target\release\beam.exe, target\release\avcodec-*.dll, target\release\avutil-*.dll, target\release\swresample-*.dll $out
Copy-Item README.md, licences\* $out
Copy-Item third_party\ffmpeg\LICENSE.txt "$out\LGPL-3.0.txt"

# The text of every licence, once, with the crates it covers.
$texts = [ordered]@{}
foreach ($package in $meta.packages | Where-Object name -NE 'beam' | Sort-Object name) {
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
Get-Item $zip | Select-Object FullName, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } } | Format-List
