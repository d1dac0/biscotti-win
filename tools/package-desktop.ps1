# Packages the Rust + Tauri desktop app as a per-user ZIP.
#
# Usage (from a Visual Studio Developer shell, so whisper.cpp can compile):
#   ./tools/package-desktop.ps1 -Version 0.1.0
#
# The output is desktop/dist/Biscotti-<version>-win-x64.zip plus its .sha256.
param(
    [string]$Version = "0.1.0",
    [string]$OutputDirectory = "",
    [switch]$SkipBuild,
    [switch]$Sign
)

$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$desktop = Join-Path $root "desktop"
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $desktop "dist" }

if (-not $SkipBuild) {
    Push-Location $desktop
    try {
        npm.cmd run build
        if ($LASTEXITCODE -ne 0) { throw "The frontend build failed." }
    } finally { Pop-Location }

    Push-Location (Join-Path $desktop "src-tauri")
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "The desktop app build failed." }
    } finally { Pop-Location }
}

$exe = Join-Path $desktop "src-tauri\target\release\biscotti-desktop.exe"
if (-not (Test-Path $exe)) {
    throw "Missing $exe. Run without -SkipBuild from a Visual Studio Developer shell (whisper.cpp needs the MSVC toolchain)."
}

$staging = Join-Path $env:TEMP "biscotti-desktop-$Version"
Remove-Item $staging -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $staging | Out-Null
Copy-Item $exe (Join-Path $staging "Biscotti.exe")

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

if (-not $Sign) {
    "Windows may warn about an unknown publisher on first run: this build is unsigned." |
        Add-Content -Encoding utf8 (Join-Path $staging "RUNNING.txt")
}

New-Item -ItemType Directory $OutputDirectory -Force | Out-Null
$zip = Join-Path $OutputDirectory "Biscotti-$Version-win-x64.zip"
Compress-Archive -Path (Join-Path $staging "*") -DestinationPath $zip -Force
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $(Split-Path $zip -Leaf)" | Set-Content -Encoding ascii "$zip.sha256"
Write-Output $zip
