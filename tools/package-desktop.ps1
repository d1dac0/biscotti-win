# Packages the Rust + Tauri desktop app as a per-user ZIP.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File tools\package-desktop.ps1 -Version 0.1.0
#   powershell -ExecutionPolicy Bypass -File tools\package-desktop.ps1 -Version 0.1.0 -Cuda
#
# -Cuda builds Whisper for NVIDIA GPUs. It needs the CUDA toolkit (CUDA_PATH),
# and it copies the CUDA runtime DLLs next to Biscotti.exe.
# The script enters the Visual Studio Developer environment itself when it
# isn't already in one, because whisper.cpp needs MSVC and CMake.
#
# The output is desktop/dist/Biscotti-<version>-win-x64[-cuda].zip plus its .sha256.
param(
    [string]$Version = "0.1.0",
    [string]$OutputDirectory = "",
    [switch]$SkipBuild,
    [switch]$Sign,
    [switch]$Cuda
)

$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$desktop = Join-Path $root "desktop"
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $desktop "dist" }
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $desktop "src-tauri\target" }

$cudaBin = $null
if ($Cuda) {
    if (-not $env:CUDA_PATH -or -not (Test-Path (Join-Path $env:CUDA_PATH "bin\nvcc.exe"))) {
        throw "-Cuda needs the CUDA toolkit: CUDA_PATH must point at an install with bin\nvcc.exe."
    }
    # CUDA 13 keeps its runtime DLLs in bin\x64; older toolkits keep them in bin.
    $cudaBin = Join-Path $env:CUDA_PATH "bin\x64"
    if (-not (Test-Path (Join-Path $cudaBin "cudart64_*.dll"))) { $cudaBin = Join-Path $env:CUDA_PATH "bin" }
}

if (-not $SkipBuild) {
    if (-not $env:VSCMD_VER) {
        $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
        $vs = if (Test-Path $vswhere) {
            & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        }
        if (-not $vs) {
            throw "No Visual Studio with the C++ build tools found. Install the 'Desktop development with C++' workload."
        }
        & (Join-Path $vs "Common7\Tools\Launch-VsDevShell.ps1") -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null
    }

    Push-Location $desktop
    try {
        npm.cmd install --no-fund --no-audit
        if ($LASTEXITCODE -ne 0) { throw "npm install failed." }
        npm.cmd run build
        if ($LASTEXITCODE -ne 0) { throw "The frontend build failed." }
    } finally { Pop-Location }

    # custom-protocol makes the exe serve its bundled UI instead of the dev server.
    $features = @("custom-protocol")
    $cargoArgs = @("build", "--release")
    if ($Cuda) {
        # The Visual Studio CMake generator can't find the CUDA toolkit; Ninja can.
        $env:CMAKE_GENERATOR = "Ninja"
        $env:PATH = "$cudaBin;$env:PATH"
        $features += "cuda"
    }
    $cargoArgs += @("--features", ($features -join ","))
    Push-Location (Join-Path $desktop "src-tauri")
    try {
        cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) { throw "The desktop app build failed." }
    } finally { Pop-Location }
}

$exe = Join-Path $targetDir "release\biscotti-desktop.exe"
if (-not (Test-Path $exe)) {
    throw "Missing $exe. Run without -SkipBuild (whisper.cpp needs the MSVC toolchain)."
}

$flavor = if ($Cuda) { "-cuda" } else { "" }
$staging = Join-Path $env:TEMP "biscotti-desktop-$Version$flavor"
Remove-Item $staging -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $staging | Out-Null
Copy-Item $exe (Join-Path $staging "Biscotti.exe")

if ($Cuda) {
    # Biscotti.exe imports the CUDA runtime and cuBLAS. Ship them beside it so
    # it starts without the toolkit's bin folder on PATH. These DLLs are on
    # NVIDIA's redistributable list.
    $cudaDlls = @("cudart64_*.dll", "cublas64_*.dll", "cublasLt64_*.dll") | ForEach-Object {
        Get-ChildItem (Join-Path $cudaBin $_)
    }
    if ($cudaDlls.Count -lt 3) { throw "Expected cudart, cublas and cublasLt DLLs in $cudaBin." }
    $cudaDlls | Copy-Item -Destination $staging
}

if ($Sign) {
    if ([string]::IsNullOrWhiteSpace($env:WINDOWS_SIGNING_PFX_BASE64) -or
        [string]::IsNullOrWhiteSpace($env:WINDOWS_SIGNING_PFX_PASSWORD)) {
        throw "Before creating a signed release, configure WINDOWS_SIGNING_PFX_BASE64 and WINDOWS_SIGNING_PFX_PASSWORD in the windows-release GitHub Environment."
    }
    $windowsKits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
    $signTool = Get-ChildItem -LiteralPath $windowsKits -Recurse -Filter signtool.exe -ErrorAction Stop |
        Where-Object { $_.FullName -match "\\x64\\signtool\.exe$" } |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending |
        Select-Object -First 1
    if (-not $signTool) { throw "SignTool was not found below $windowsKits" }
    $certificatePath = Join-Path $env:TEMP "biscotti-desktop-signing.pfx"
    try {
        [IO.File]::WriteAllBytes($certificatePath, [Convert]::FromBase64String($env:WINDOWS_SIGNING_PFX_BASE64))
        & $signTool.FullName sign /fd SHA256 /f $certificatePath /p $env:WINDOWS_SIGNING_PFX_PASSWORD /tr "http://timestamp.digicert.com" /td SHA256 (Join-Path $staging "Biscotti.exe")
        if ($LASTEXITCODE -ne 0) { throw "Signing Biscotti.exe failed." }
    } finally {
        Remove-Item $certificatePath -Force -ErrorAction SilentlyContinue
    }
}

@"
Biscotti $Version for Windows x64 (per-user ZIP)

1. Unzip anywhere you can write, for example %LOCALAPPDATA%\Programs\Biscotti.
2. Run Biscotti.exe.

Your meetings live in %LOCALAPPDATA%\BiscottiWin and are never uploaded.
The Microsoft Edge WebView2 runtime is required; Windows 10/11 already ships it.
Whisper models and the local AI model download on first use from Settings.
"@ | Set-Content -Encoding utf8 (Join-Path $staging "RUNNING.txt")

if ($Cuda) {
    "This build runs Whisper on an NVIDIA GPU (set Settings > Whisper runtime to Auto or GPU). It needs a current NVIDIA driver and falls back to the CPU without one." |
        Add-Content -Encoding utf8 (Join-Path $staging "RUNNING.txt")
}

if (-not $Sign) {
    "Windows may warn about an unknown publisher on first run: this build is unsigned." |
        Add-Content -Encoding utf8 (Join-Path $staging "RUNNING.txt")
}

New-Item -ItemType Directory $OutputDirectory -Force | Out-Null
$zip = Join-Path $OutputDirectory "Biscotti-$Version-win-x64$flavor.zip"
Compress-Archive -Path (Join-Path $staging "*") -DestinationPath $zip -Force
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $(Split-Path $zip -Leaf)" | Set-Content -Encoding ascii "$zip.sha256"
Write-Output $zip
