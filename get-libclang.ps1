# Downloads libclang to third_party\clang. Only the build needs it, to read the headers of FFmpeg, and nothing of it goes into beam.
param([string]$Folder = "$PSScriptRoot\third_party\clang")
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar slows the download down

# The package for Python, because it is LLVM's own libclang alone, and LLVM itself is more than ten times as large.
$url = 'https://files.pythonhosted.org/packages/0b/2d/3f480b1e1d31eb3d6de5e3ef641954e5c67430d5ac93b7fa7e07589576c7/libclang-18.1.1-py2.py3-none-win_amd64.whl'
$zipHash = '4dd2d3b82fab35e2bf9ca717d7b63ac990a3519c7e312f19fa8e86dcc712f7fb'

$Folder = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Folder)
if (Test-Path -LiteralPath $Folder) {
    "$Folder exists already. Nothing was changed."
    return
}

# Everything happens in a new folder next to it, so that a half-finished one never looks ready.
$new = "$Folder.new-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $new | Out-Null
try {
    'Downloading libclang 18.1.1 (about 26 MB)'
    Invoke-WebRequest $url -OutFile "$new\libclang.zip" -UserAgent 'curl/8'
    $hash = (Get-FileHash "$new\libclang.zip").Hash
    if ($hash -ne $zipHash) { throw "the download has the wrong checksum, so nothing was unpacked. Expected $zipHash, got $($hash.ToLower())" }
    Expand-Archive "$new\libclang.zip" "$new\unpacked"
    # A virus scanner may still be reading the new files, and then the folder cannot be moved yet.
    for ($try = 1; ; $try++) {
        try { Move-Item "$new\unpacked\libclang-18.1.1.data\platlib" $Folder; break } catch { if ($try -eq 20) { throw } }
        Start-Sleep 1
    }
} finally {
    Remove-Item -Recurse -Force $new -ErrorAction Continue
}
"libclang is in $Folder"
