# Puts onnxruntime.dll and DirectML.dll beside a Horadric build, so
# dictation can run Parakeet (crates/horadric-memory/src/parakeet.rs loads
# them from the folder of the running horadric.exe, never from System32).
#
# Both come from Microsoft's NuGet packages, pinned by version and hash:
# Microsoft.ML.OnnxRuntime.DirectML for onnxruntime.dll and
# Microsoft.AI.DirectML for DirectML.dll. The packages are kept in
# target\onnxruntime so a clean build copies again without downloading.
#
#   tools\onnxruntime\fetch.ps1                 # target\debug and target\release
#   tools\onnxruntime\fetch.ps1 -To C:\some\dir  # anywhere else
#
# A build without them still runs: dictation stays on Whisper.
#
# The DLL hashes are pinned again in EXTRAS in
# crates/horadric-core/src/release.rs, which reload, install, release sign
# and the updater check against. A new version changes both.

param([string[]]$To)

$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot\..\.."
if (-not $To) { $To = @("$root\target\debug", "$root\target\release") }

$packages = @(
    @{
        Id = 'microsoft.ml.onnxruntime.directml'; Version = '1.24.4'
        Sha256 = '57e9f11b73437bef7a309496135d4c1f96b1a8e9ddba60013fa27bfc1d788681'
        File = 'runtimes/win-x64/native/onnxruntime.dll'
        FileSha256 = 'e7eedec6a6f26dc39dc948276a75ef6d2bee3fff944d874ceed0bbd3b97bff40'
    },
    @{
        Id = 'microsoft.ai.directml'; Version = '1.15.4'
        Sha256 = '4e7cb7ddce8cf837a7a75dc029209b520ca0101470fcdf275c1f49736a3615b9'
        File = 'bin/x64-win/DirectML.dll'
        FileSha256 = '9c9e6d822561c6c41b90e6994b3e8857cf1d66dbfb1e0c4c799c7c89b4e92da1'
    }
)

$cache = "$root\target\onnxruntime"
New-Item -ItemType Directory -Force $cache | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem

foreach ($p in $packages) {
    $name = Split-Path $p.File -Leaf
    $dll = Join-Path $cache $name
    if (-not (Test-Path $dll) -or (Get-FileHash $dll -Algorithm SHA256).Hash -ne $p.FileSha256) {
        $nupkg = Join-Path $cache "$($p.Id).$($p.Version).nupkg"
        if (-not (Test-Path $nupkg) -or (Get-FileHash $nupkg -Algorithm SHA256).Hash -ne $p.Sha256) {
            $url = "https://api.nuget.org/v3-flatcontainer/$($p.Id)/$($p.Version)/$($p.Id).$($p.Version).nupkg"
            Write-Host "Fetching $url"
            Invoke-WebRequest -Uri $url -OutFile $nupkg -UseBasicParsing
            $got = (Get-FileHash $nupkg -Algorithm SHA256).Hash
            if ($got -ne $p.Sha256) { Remove-Item $nupkg; throw "$($p.Id) has SHA-256 $got, not $($p.Sha256)" }
        }
        $zip = [System.IO.Compression.ZipFile]::OpenRead($nupkg)
        try {
            $entry = $zip.Entries | Where-Object { $_.FullName -eq $p.File }
            if (-not $entry) { throw "$($p.Id) has no $($p.File)" }
            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $dll, $true)
        } finally { $zip.Dispose() }
        $got = (Get-FileHash $dll -Algorithm SHA256).Hash
        if ($got -ne $p.FileSha256) { Remove-Item $dll; throw "$name has SHA-256 $got, not $($p.FileSha256)" }
    }
    foreach ($dir in $To) {
        New-Item -ItemType Directory -Force $dir | Out-Null
        Copy-Item $dll (Join-Path $dir $name) -Force
        Write-Host "$name -> $dir"
    }
}
