# Puts together the GStreamer that beam is made with: a few libraries of the official build, and two plugins that are
# built here from its source with a small patch. Only needed for a new version of GStreamer or of the patches.
# Everybody else gets the result with get-gstreamer.ps1.
param(
    # Where the result goes, as a folder and as a zip next to it.
    [Parameter(Mandatory)][string]$Out,
    # The official installer unpacks to here. Its "runtime" and "development" parts are needed.
    [string]$Official = "$env:LOCALAPPDATA\Programs\gstreamer\1.0\msvc_x86_64"
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$version = '1.28.9'
$source = "https://gstreamer.freedesktop.org/src/gst-plugins-bad/gst-plugins-bad-$version.tar.xz"
$sourceHash = '4a4e0b7bf84f868378c48f143a7ac3a98923b488a5b74f1a35ba46bc3c43f6b1'
# GStreamer's own copy of this file is of 12.0, which does not know how to use two encoders for one picture yet.
$nvidia = 'https://raw.githubusercontent.com/FFmpeg/nv-codec-headers/n12.1.14.0/include/ffnvcodec/nvEncodeAPI.h'
$nvidiaHash = 'dbdaa8bcbc2b9325bd24bc68b36170a8432411518040e8d4c8421608cf217425'
# The plugins, and what they need. Found with `dumpbin /dependents`.
$plugins = 'gstd3d11', 'gstqsv', 'gstvideoparsersbad'
$libraries = 'ffi-7', 'gio-2.0-0', 'glib-2.0-0', 'gmodule-2.0-0', 'gobject-2.0-0', 'gstaudio-1.0-0', 'gstbase-1.0-0',
    'gstcodecparsers-1.0-0', 'gstcodecs-1.0-0', 'gstcuda-1.0-0', 'gstd3d11-1.0-0', 'gstd3d12-1.0-0',
    'gstd3dshader-1.0-0', 'gstdxva-1.0-0', 'gstgl-1.0-0', 'gstpbutils-1.0-0', 'gstreamer-1.0-0', 'gsttag-1.0-0',
    'gstvideo-1.0-0', 'intl-8', 'opus-0', 'orc-0.4-0', 'pcre2-8-0', 'z-1'
# GStreamer is built against Microsoft's runtime, which not every PC has.
$runtime = 'msvcp140', 'vcruntime140', 'vcruntime140_1'
$linked = 'gio-2.0', 'glib-2.0', 'gobject-2.0', 'gstd3d11-1.0', 'gstreamer-1.0', 'opus'

if (Test-Path -LiteralPath $Out) { throw "$Out exists already" }
if ((Get-Content "$Official\lib\pkgconfig\gstreamer-1.0.pc") -notcontains "Version: $version") { throw "$Official is not GStreamer $version" }

function Get-Checked($address, $file, $hash) {
    Invoke-WebRequest $address -OutFile $file -UserAgent 'curl/8'
    $is = (Get-FileHash $file).Hash
    if ($is -ne $hash) { throw "$address has the wrong checksum: expected $hash, got $($is.ToLower())" }
}

$work = Join-Path ([IO.Path]::GetTempPath()) "beam-gstreamer-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $work | Out-Null
try {
    Get-Checked $source "$work\source.tar.xz" $sourceHash
    tar -xf "$work\source.tar.xz" -C $work --exclude '*/tests/*' --exclude '*/po/*'
    $code = "$work\gst-plugins-bad-$version"
    Get-Checked $nvidia "$code\sys\nvcodec\nvEncodeAPI.h" $nvidiaHash
    foreach ($patch in 'nvidia', 'amd') {
        git -C $code apply --ignore-whitespace "$PSScriptRoot\$patch.patch"
        if ($LASTEXITCODE) { throw "$patch.patch does not fit" }
    }
    Copy-Item "$PSScriptRoot\beamnvidia.cpp" "$code\sys\nvcodec"
    Copy-Item "$PSScriptRoot\beamamd.cpp" "$code\sys\amfcodec"

    New-Item -ItemType Directory "$Out\bin", "$Out\lib", "$Out\licences" | Out-Null
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $studio = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (-not $studio) { throw 'no Visual C++ build tools' }
    $flags = '/nologo /LD /O2 /MD /EHsc /std:c++17 /w /Brepro /DGST_USE_UNSTABLE_API /DNOMINMAX /D_USE_MATH_DEFINES ' +
        "/DVERSION=\`"$version\`" /DPACKAGE_VERSION=\`"$version\`" /DGST_LICENSE=\`"LGPL\`" " +
        '/DPACKAGE=\"gst-plugins-bad\" /DGETTEXT_PACKAGE=\"gst-plugins-bad-1.0\" /DLOCALEDIR=\"locale\" ' +
        '/DGST_PACKAGE_NAME=\"beam\" /DGST_PACKAGE_ORIGIN=\"beam\" ' +
        "/I. /Iinclude /I`"$code\gst-libs`" /I`"$code\gst-libs\gst\cuda\stub`" " +
        ('include\gstreamer-1.0', 'include\glib-2.0', 'lib\glib-2.0\include', 'lib\gstreamer-1.0\include', 'include' |
            ForEach-Object { "/I`"$Official\$_`"" }) -join ' '
    $link = "/link /Brepro /LIBPATH:`"$Official\lib`" " + (('gstreamer-1.0', 'gstbase-1.0', 'gstvideo-1.0', 'gstpbutils-1.0',
        'gstcodecparsers-1.0', 'gstd3d11-1.0', 'gstcuda-1.0', 'gobject-2.0', 'glib-2.0', 'gmodule-2.0', 'intl', 'd3d11',
        'dxgi', 'winmm', 'runtimeobject' | ForEach-Object { "$_.lib" }) -join ' ')
    $build = @(
        @{ name = 'beamnvidia'; folder = 'nvcodec'; files = 'gstnvencobject.cpp gstnvencoder.cpp gstnvh265encoder.cpp gstnvav1encoder.cpp gstnvcodecutils.cpp gstnvenc.c gstcuvidloader.c beamnvidia.cpp' }
        @{ name = 'beamamd'; folder = 'amfcodec'; files = 'gstamfencoder.cpp gstamfh265enc.cpp gstamfutils.cpp beamamd.cpp' }
    )
    foreach ($one in $build) {
        Set-Content "$code\sys\$($one.folder)\build.cmd" @"
@echo off
call "$studio\VC\Auxiliary\Build\vcvars64.bat" >nul
cl $flags $($one.files) /Fe$($one.name).dll $link
"@
        Push-Location "$code\sys\$($one.folder)"
        $said = cmd /c "$code\sys\$($one.folder)\build.cmd" 2>&1
        $failed = $LASTEXITCODE
        Pop-Location
        if ($failed) { throw "$($one.name) was not built:`n$($said -join "`n")" }
        Copy-Item "$code\sys\$($one.folder)\$($one.name).dll" "$Out\bin"
    }

    $libraries | ForEach-Object { Copy-Item "$Official\bin\$_.dll" "$Out\bin" }
    $plugins | ForEach-Object { Copy-Item "$Official\lib\gstreamer-1.0\$_.dll" "$Out\bin" }
    $runtime | ForEach-Object { Copy-Item "$env:SystemRoot\System32\$_.dll" "$Out\bin" }
    $linked | ForEach-Object { Copy-Item "$Official\lib\$_.lib" "$Out\lib" }
    $given = @{
        'LGPL-2.0-or-later.txt' = 'gstreamer-1.0\LGPL-2.0-or-later.txt'; 'opus.txt' = 'opus\COPYING'; 'orc.txt' = 'orc\COPYING'
        'pcre2.txt' = 'pcre2\LICENCE'; 'zlib.txt' = 'zlib\README'; 'libffi.txt' = 'libffi\LICENSE'
    }
    $given.GetEnumerator() | ForEach-Object { Copy-Item "$Official\share\licenses\$($_.Value)" "$Out\licences\$($_.Key)" }
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction Continue
}
Compress-Archive "$Out\*" "$Out.zip"
"The zip:  $((Get-FileHash "$Out.zip").Hash.ToLower())"
Get-ChildItem "$Out\bin" | ForEach-Object { "    '$($_.Name)' = '$((Get-FileHash $_).Hash.ToLower())'" }
