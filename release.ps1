# Builds target\beam-app-<version>.zip: the app, the command line and everything else a friend needs, with the licences
# that have to go along.
param(
    # Without a connection, build even though the libraries cannot be checked for new security holes.
    [switch]$AllowOffline
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
.\get-ffmpeg.ps1 -Check
.\get-gstreamer.ps1 -Check
.\check-libraries.ps1 -AllowOffline:$AllowOffline
# The compiler writes the paths of source files into the program, and those hold the name of whoever
# built it. Shorten them, and make sure that it worked.
$flags = @(
    "--remap-path-prefix=$PSScriptRoot=beam"
    "--remap-path-prefix=$(if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" })=cargo"
    "--remap-path-prefix=$(rustc --print sysroot)=rust"
    '-Clink-arg=/PDBALTPATH:%_PDB%'
)
cargo build --release --locked --workspace --config "target.x86_64-pc-windows-msvc.rustflags=[$(($flags | ForEach-Object { "'$_'" }) -join ', ')]"
if ($LASTEXITCODE) { throw 'the build failed' }

$meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
$ours = $meta.packages | Where-Object name -In 'beam', 'beam-app'
$version = ($ours | Where-Object name -EQ 'beam-app').version
$needs = @{}
$meta.resolve.nodes | ForEach-Object { $needs[$_.id] = $_.dependencies }
$used = [Collections.Generic.HashSet[string]]::new()
$next = [Collections.Generic.Stack[string]]::new()
$ours | ForEach-Object { $next.Push($_.id) }
while ($next.Count) {
    $id = $next.Pop()
    if ($used.Add($id)) { $needs[$id] | ForEach-Object { $next.Push($_) } }
}
$out = "target\beam-app-$version"
if (Test-Path $out) { Remove-Item -Recurse $out }
New-Item -ItemType Directory $out | Out-Null
# The DLLs come from the folders that were checked.
$dlls = @('avcodec', 'avutil', 'swresample' | ForEach-Object { "third_party\ffmpeg\bin\$_-*.dll" }) + 'third_party\gstreamer\bin\*.dll'
Copy-Item (@('target\release\beam-app.exe', 'target\release\beam.exe', 'app\START HERE.txt') + $dlls) $out
Copy-Item README.md, GUIDE.md, LICENSE, licences\* $out
# The pictures in README.md.
New-Item -ItemType Directory "$out\assets" | Out-Null
Copy-Item assets\app-*.png, assets\*.svg "$out\assets"
Copy-Item third_party\ffmpeg\LICENSE.txt "$out\LGPL-3.0.txt"
# The licences of GStreamer and what comes with it, in one file.
Get-ChildItem third_party\gstreamer\licences | ForEach-Object { "$($_.BaseName)`n`n$((Get-Content -Raw $_).Trim())`n`n$('-' * 80)`n" } |
    Set-Content "$out\LICENSES-GStreamer.txt"

# The text of every licence, once, with the crates it covers.
$texts = [ordered]@{}
foreach ($package in $meta.packages | Where-Object { $used.Contains($_.id) -and $_.name -notin 'beam', 'beam-app', 'beam-ui' } | Sort-Object name) {
    $name = "$($package.name) $($package.version) ($($package.license))"
    $folder = Split-Path $package.manifest_path
    $files = @(Get-ChildItem $folder -File | Where-Object Name -Match '^(licen[sc]e|copying|notice|unlicense)') +
        @(Get-ChildItem "$folder\LICENSES" -File -ErrorAction Ignore)
    $found = if ($files) { $files | ForEach-Object { (Get-Content -Raw $_).Trim() } } else { "The package has no licence file of its own. It is used under the licence named above; the text of Apache-2.0 is in this file.`nSource: https://crates.io/crates/$($package.name)/$($package.version)" }
    foreach ($text in $found) { $texts[$text] = @($texts[$text]) + $name | Where-Object { $_ } }
}
$texts.GetEnumerator() | ForEach-Object { "$($_.Value -join "`n")`n`n$($_.Key)`n`n$('-' * 80)`n" } |
    Set-Content "$out\LICENSES-Rust.txt"
foreach ($file in Get-ChildItem $out -File) {
    $bytes = [IO.File]::ReadAllBytes($file)
    foreach ($encoding in [Text.Encoding]::Latin1, [Text.Encoding]::Unicode) {
        if ($encoding.GetString($bytes).Contains($env:USERNAME, 'OrdinalIgnoreCase')) { throw "$($file.Name) contains your user name" }
    }
}

$zip = "$out.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive "$out\*" $zip
$sum = "$((Get-FileHash $zip).Hash.ToLower())  $(Split-Path -Leaf $zip)"
Set-Content "$zip.sha256" "$sum`n" -NoNewline
Get-Item $zip | Select-Object FullName, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } } | Format-List
"SHA-256: $sum"
