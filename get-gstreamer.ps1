# Downloads the one GStreamer that beam is made with to third_party\gstreamer.
# With -Check it downloads nothing, and makes sure that the files there are the ones from that build.
param(
    [string]$Folder = "$PSScriptRoot\third_party\gstreamer",
    [switch]$Check
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar slows the download down

# To change it, change all of this. vendor\gstreamer\make.ps1 puts a new one together and says the checksums. It lies in
# a release of beam's own, with the source of everything in it. The LGPL asks for the source, so give a new one a release
# like that too.
$release = 'gstreamer-1.28.9-beam-1'
$zipHash = '46ada76caf37e7a550cdb582021c641255ad55adef2e26f2d64492392f6fb15c'
# The files that go along with beam.exe.
$hashes = @{
    'beamamd.dll'               = '99eb4c8808505aed7fdf5773a4aceaf6c86f3138862756ffeda495ae363fb11c'
    'beamnvidia.dll'            = '2a11be57992ad34144c66ec8a707940fe57bed4cdc86d8db8075e49ee5a451a5'
    'ffi-7.dll'                 = '4ecf5f88b179103206f5b49e8a425bd489124b46c90dbdf489b147119b96c558'
    'gio-2.0-0.dll'             = '37c13fbe3516e5d8e7d9816550a2e313f86a4e161b06c6561312d060c9c6faf8'
    'glib-2.0-0.dll'            = 'd0ac72ae4c3b204742c56b5d9c1b74428b04ec9445bc67a5db54c8800010ec10'
    'gmodule-2.0-0.dll'         = '2178864cfe8de39e9a49db14cffdd2c7f776bd6b7f2e5f1c2bc2dc3e560d623b'
    'gobject-2.0-0.dll'         = 'b43379235ef702d08c80108a6171434c3792f1ecdf843226127be26e3bed0a65'
    'gstaudio-1.0-0.dll'        = '337878a9a20873e3a20bb22660a20656b373807faa42557c4f3e1a55763e4505'
    'gstbase-1.0-0.dll'         = '040164d15e312d3b561fbf22eaffcf6830ee9f57c92b9517e6f9ed26f963db98'
    'gstcodecparsers-1.0-0.dll' = 'd524bba987b7652814792b8df5976805df833521954693c672179a8b53b974eb'
    'gstcodecs-1.0-0.dll'       = 'dcdd4e3736a2442eb252f0a55651173b72ffa3655a8eb4dee910ec2bc087cecf'
    'gstcuda-1.0-0.dll'         = '331d145a55b3ef95f0dfee09129a49b90a4cb1c2dc04a9ec3608321cb4aba891'
    'gstd3d11-1.0-0.dll'        = '1525f2cff7a69b6e731c3e11c6b8534d01e43aac28ed9c6876c87cd43076cd32'
    'gstd3d11.dll'              = '178489dbccb3e9dcc92db20875176dca1df71892a9b1787ab4342f0465250b96'
    'gstd3d12-1.0-0.dll'        = '25efa98b5cebfb89e8df6df6914b92a5be2236030d69a144e9123c86917ac2a3'
    'gstd3dshader-1.0-0.dll'    = '1238d9661aff5bb79d2a08b30db19ea223cfab8fe20770face99d125da73d88e'
    'gstdxva-1.0-0.dll'         = '64f43c5ab919e88cb398a27b13179774c76e3eafbacaa1753e33f7e90203e597'
    'gstgl-1.0-0.dll'           = '4bff6256f48cf6607fdab37e341cb25a3d2c8ca2f47adc723e3c00d85b1868f1'
    'gstpbutils-1.0-0.dll'      = '59eaa002a9092a5033cfa0990a2133bc327e3e366d1cb2e3b191b1ea5231d57b'
    'gstqsv.dll'                = 'd9912727264be006136abb6513475e7bc270e2680fb19bb48846ab1e8d21cb42'
    'gstreamer-1.0-0.dll'       = '87b7c83e8b32a8b7cf01cddf89050a31876282334f54880ab2f9c0452f498271'
    'gsttag-1.0-0.dll'          = 'e118d2560ca61fcd95faa95fb7dc96642cc1428f2f75aeff42a9b96cb3897172'
    'gstvideo-1.0-0.dll'        = '4bbcec3ac18943685792e21910e1878bfc61ecc165b64daf5341b9fff9f216af'
    'gstvideoparsersbad.dll'    = '385d73ca995b9dba1c4edf4a097aa7bbdb7f25a3846310bf776a80b99b1a2f2f'
    'intl-8.dll'                = '1aff8185477a49b715e86e92b9d355f8b07b2050769f7093a2089af19cc0274c'
    'msvcp140.dll'              = '59d325227321d52b9a523ea401ce6787a5d59f78229a0ff3a6f124e5d3445685'
    'opus-0.dll'                = '2ed3a99bd764ea239d1d05bc2426760cae4c0320cedf0ba5c4a83b0d3e476e90'
    'orc-0.4-0.dll'             = '5ff631a8a3117c112f7a82ecc02b24670444761445f6076ca5c5eb96fdae4caf'
    'pcre2-8-0.dll'             = 'a20dd98a455b5bd6600e2114bac68dd974540a0b29b107b39448d5a103df5866'
    'vcruntime140.dll'          = 'eb1ee979bf02324712346e5bdbfc59c785388bc50d18cc2688aae4b0734915a0'
    'vcruntime140_1.dll'        = 'a14b4a42a2c6df04d6d53a8340816023d953406f7f3d94996c7cab30c414ff63'
    'z-1.dll'                   = 'd8658da4c813cc6b616ad7bbe315c246929179ae5baa07ac8b76df89040b0fca'
}

function Assert-Files($folder) {
    $found = @(Get-ChildItem "$folder\bin" -File -ErrorAction Ignore)
    $wrong = @($found | Where-Object { (Get-FileHash $_).Hash -ne $hashes[$_.Name] } | ForEach-Object Name)
    $wrong += $hashes.Keys | Where-Object { $_ -notin $found.Name }
    if ($wrong) { throw "$folder is not $release. Wrong or missing: $(($wrong | Sort-Object) -join ', '). Move that folder away and run get-gstreamer.ps1." }
}

$Folder = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Folder)
if ($Check) {
    Assert-Files $Folder
    "GStreamer is $release"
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
    "Downloading $release (about 7 MB)"
    Invoke-WebRequest "https://github.com/BENBRIKMouad/beam/releases/download/$release/$release.zip" -OutFile "$new\gstreamer.zip" -UserAgent 'curl/8'
    $hash = (Get-FileHash "$new\gstreamer.zip").Hash
    if ($hash -ne $zipHash) { throw "the download has the wrong checksum, so nothing was unpacked. Expected $zipHash, got $($hash.ToLower())" }
    Expand-Archive "$new\gstreamer.zip" "$new\unpacked"
    Assert-Files "$new\unpacked"
    # A virus scanner may still be reading the new files, and then the folder cannot be moved yet.
    for ($try = 1; ; $try++) {
        try { Move-Item "$new\unpacked" $Folder; break } catch { if ($try -eq 20) { throw } }
        Start-Sleep 1
    }
} finally {
    Remove-Item -Recurse -Force $new -ErrorAction Continue
}
"GStreamer is in $Folder"
