# Downloads the one FFmpeg build that beam is made with to third_party\ffmpeg.
# With -Check it downloads nothing, and makes sure that the DLLs there are the ones from that build.
param(
    [string]$Folder = "$PSScriptRoot\third_party\ffmpeg",
    [switch]$Check
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar slows the download down

# To change the build, change all of this. BtbN deletes daily builds after about two weeks, so a copy lies in a
# release of beam's own, with the source of FFmpeg and the scripts that built it. The LGPL asks for the source, so
# give a new build a release like that one too. The build of BtbN was autobuild-2026-12-22-12-44: the last one of
# November lacks a fix in the HEVC decoder (d51bb70aed) for a hole that a video could use.
$release = 'ffmpeg-n9.1-55-g7b14643730'
$name = 'ffmpeg-n9.1-55-g7b14643730-win64-lgpl-shared-9.1'
$zipHash = '05e6a1318a8074f6e37cb4b83d0d45e09e4d21ee8156691c471da3a4f5cb7743'
# The DLLs that go along with beam.exe.
$dllHashes = @{
    'avcodec-63.dll'   = '1675151b9bb05c012f047733d43ad97bc7787fa89ecda23be8b33ad70b60c937'
    'avutil-61.dll'    = '8e8b0c17704385fad4efd90fd09a54d53611644c8de23158f0c903a10b4233f3'
    'swresample-7.dll' = 'deffb859e5fdafcb37368ed1a55a24cfb2fd075d75d25f2c3e33495e408b7931'
}

function Assert-Dlls($folder) {
    $found = @(Get-ChildItem "$folder\bin\*" -Include avcodec-*.dll, avutil-*.dll, swresample-*.dll -ErrorAction Ignore)
    $wrong = @($found | Where-Object { (Get-FileHash $_).Hash -ne $dllHashes[$_.Name] } | ForEach-Object Name)
    $wrong += $dllHashes.Keys | Where-Object { $_ -notin $found.Name }
    if ($wrong) { throw "$folder is not the build $name. Wrong or missing: $(($wrong | Sort-Object) -join ', '). Move that folder away and run get-ffmpeg.ps1." }
}

$Folder = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Folder)
if ($Check) {
    Assert-Dlls $Folder
    "FFmpeg is $name"
    return
}
if (Test-Path -LiteralPath $Folder) {
    "$Folder exists already. Nothing was changed."
    return
}

# Everything happens in a new folder next to it, so that a half-finished one never looks ready.
$new = "$Folder.new-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $new | Out-Null
try {
    "Downloading $name (about 80 MB)"
    Invoke-WebRequest "https://github.com/BENBRIKMouad/beam/releases/download/$release/$name.zip" -OutFile "$new\ffmpeg.zip" -UserAgent 'curl/8'
    $hash = (Get-FileHash "$new\ffmpeg.zip").Hash
    if ($hash -ne $zipHash) { throw "the download has the wrong checksum, so nothing was unpacked. Expected $zipHash, got $($hash.ToLower())" }
    Expand-Archive "$new\ffmpeg.zip" "$new\unpacked"
    Assert-Dlls "$new\unpacked\$name"
    # A virus scanner may still be reading the new files, and then the folder cannot be moved yet.
    for ($try = 1; ; $try++) {
        try { Move-Item "$new\unpacked\$name" $Folder; break } catch { if ($try -eq 20) { throw } }
        Start-Sleep 1
    }
} finally {
    Remove-Item -Recurse -Force $new -ErrorAction Continue
}
"FFmpeg is in $Folder"
