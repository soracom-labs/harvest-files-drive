<#
.SYNOPSIS
    Build script for harvest-files-drive on Windows.
    Automatically discovers libclang, WinFsp, and NSIS paths without hardcoded paths.

.DESCRIPTION
    Usage:
        .\build.cmd                # Or .\build.ps1 (Debug build)
        .\build.cmd -Release       # Release build (copies to bin\ if possible)
        .\build.cmd -Installer     # Release build and create installer with NSIS
        .\build.cmd -Check         # Fast syntax/type check (cargo check)
        .\build.cmd -Test          # Run unit tests (cargo test)
#>

[CmdletBinding()]
param(
    [switch]$Release,
    [switch]$Installer,
    [switch]$Check,
    [switch]$Test,
    [string]$Version
)

$ErrorActionPreference = "Stop"

# -Installer 指定時は自動的に -Release を有効化
if ($Installer) {
    $Release = $true
}

# スクリプト自身のディレクトリ（プロジェクトルート）に移動
Set-Location -Path $PSScriptRoot

# バージョン番号の決定
if ($Version) {
    $version = $Version.TrimStart('v')
    Write-Host "Project Version (override): v$version" -ForegroundColor Cyan
} else {
    # Cargo.toml からバージョン番号を取得 (Source of Truth)
    $cargoTomlPath = Join-Path $PSScriptRoot "Cargo.toml"
    if (-not (Test-Path $cargoTomlPath)) {
        Write-Error "Cargo.toml not found at: $cargoTomlPath"
        exit 1
    }
    $versionMatch = Select-String -Path $cargoTomlPath -Pattern '(?m)^version\s*=\s*"([^"]+)"'
    if (-not $versionMatch) {
        Write-Error "Could not extract package version from Cargo.toml."
        exit 1
    }
    $version = $versionMatch.Matches[0].Groups[1].Value
    Write-Host "Project Version: v$version" -ForegroundColor Cyan
}

# 1. LIBCLANG_PATH の自動探索 (未設定の場合)
if (-not $env:LIBCLANG_PATH) {
    Write-Host "[1/4] Searching for libclang.dll..." -ForegroundColor Cyan

    $candidates = @(
        # LLVM 公式インストーラ標準パス
        "$env:ProgramFiles\LLVM\bin",
        "${env:ProgramFiles(x86)}\LLVM\bin",
        # Visual Studio 付属 LLVM
        "$env:ProgramFiles\Microsoft Visual Studio\2022\*\VC\Tools\Llvm\bin",
        "$env:ProgramFiles\Microsoft Visual Studio\2022\*\VC\Tools\Llvm\x64\bin",
        "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2019\*\VC\Tools\Llvm\bin",
        # Python site-packages (pip install clang / libclang)
        "$env:LOCALAPPDATA\Packages\PythonSoftwareFoundation.*\LocalCache\local-packages\Python*\site-packages\clang\native",
        "$env:APPDATA\Python\Python*\site-packages\clang\native",
        "$env:LOCALAPPDATA\Programs\Python\Python*\Lib\site-packages\clang\native"
    )

    foreach ($candPattern in $candidates) {
        $found = Get-Item -Path $candPattern -ErrorAction SilentlyContinue | Where-Object {
            Test-Path (Join-Path $_.FullName "libclang.dll")
        } | Select-Object -First 1

        if ($found) {
            $env:LIBCLANG_PATH = $found.FullName
            Write-Host "      Found libclang at: $env:LIBCLANG_PATH" -ForegroundColor Green
            break
        }
    }

    if (-not $env:LIBCLANG_PATH) {
        Write-Warning "Could not find libclang.dll automatically."
        Write-Warning "Please install LLVM ('winget install LLVM.LLVM') or run 'pip install clang'."
    }
} else {
    Write-Host "[1/4] Using existing LIBCLANG_PATH: $env:LIBCLANG_PATH" -ForegroundColor Green
}

# 2. WinFsp の PATH 追加 (未追加の場合)
Write-Host "[2/4] Checking WinFsp runtime..." -ForegroundColor Cyan
$winfspPaths = @(
    "${env:ProgramFiles(x86)}\WinFsp\bin",
    "$env:ProgramFiles\WinFsp\bin"
)
foreach ($wfp in $winfspPaths) {
    if ((Test-Path $wfp) -and ($env:PATH -notlike "*$wfp*")) {
        $env:PATH = "$wfp;$env:PATH"
        Write-Host "      Added WinFsp to PATH: $wfp" -ForegroundColor Green
        break
    }
}

# 3. WSL から Windows 側の cargo を実行した際のファイルパーミッションエラーを防ぐため
# CARGO_TARGET_DIR が未指定ならローカルキャッシュを指定
if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = Join-Path $env:USERPROFILE ".cache\cargo-target\harvest-files-drive"
}

# 4. cargo コマンドの実行
$cargoArgs = @()
if ($Check) {
    $cargoArgs += "check"
} elseif ($Test) {
    $cargoArgs += "test"
} else {
    $cargoArgs += "build"
    if ($Release) {
        $cargoArgs += "--release"
    }
}

Write-Host "[3/4] Running: cargo $cargoArgs" -ForegroundColor Cyan
& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

# 5. release ビルド時は bin\ へのコピーも試行
$binExeToPackage = $null
if ($Release -and -not $Check -and -not $Test) {
    $srcExe = Join-Path $env:CARGO_TARGET_DIR "release\harvest-files-drive.exe"
    $destDir = Join-Path $PSScriptRoot "bin"
    $destExe = Join-Path $destDir "harvest-files-drive.exe"

    if (Test-Path $srcExe) {
        if (-not (Test-Path $destDir)) {
            New-Item -ItemType Directory -Path $destDir | Out-Null
        }
        try {
            Copy-Item -Path $srcExe -Destination $destExe -Force -ErrorAction Stop
            Write-Host "Successfully copied binary to: $destExe" -ForegroundColor Green
            $binExeToPackage = $destExe
        } catch {
            Write-Host "Note: Could not copy to $destExe (the file might currently be running as a drive)." -ForegroundColor Yellow
            Write-Host "The compiled release binary is ready at: $srcExe" -ForegroundColor Green
            $binExeToPackage = $srcExe
        }
    }
}

# 6. -Installer 指定時は NSIS によるインストーラー作成を実行
if ($Installer -and -not $Check -and -not $Test) {
    Write-Host "[4/4] Building Installer with NSIS..." -ForegroundColor Cyan

    # makensis.exe の探索
    $makensisCandidates = @(
        (Get-Command makensis.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
        (Join-Path $env:LOCALAPPDATA "Programs\NSIS\makensis.exe"),
        "${env:ProgramFiles(x86)}\NSIS\makensis.exe",
        "$env:ProgramFiles\NSIS\makensis.exe"
    )

    $makensisExe = $null
    foreach ($cand in $makensisCandidates) {
        if ($cand -and (Test-Path $cand)) {
            $makensisExe = $cand
            break
        }
    }

    if (-not $makensisExe) {
        Write-Error @"
NSIS (makensis.exe) was not found.
Please install NSIS using winget:
    winget install NSIS.NSIS
After installing, restart your terminal or ensure makensis.exe is in your PATH.
"@
        exit 1
    }

    Write-Host "      Found makensis at: $makensisExe" -ForegroundColor Green

    # パッケージ対象バイナリの確定
    if (-not $binExeToPackage) {
        $candidateBin = Join-Path $PSScriptRoot "bin\harvest-files-drive.exe"
        $candidateRelease = Join-Path $env:CARGO_TARGET_DIR "release\harvest-files-drive.exe"
        if (Test-Path $candidateBin) {
            $binExeToPackage = $candidateBin
        } elseif (Test-Path $candidateRelease) {
            $binExeToPackage = $candidateRelease
        } else {
            Write-Error "Could not find harvest-files-drive.exe to package into installer."
            exit 1
        }
    }

    # dist\ ディレクトリの確認/作成
    $distDir = Join-Path $PSScriptRoot "dist"
    if (-not (Test-Path $distDir)) {
        New-Item -ItemType Directory -Path $distDir | Out-Null
    }


    # NSIS スクリプトの実行
    $nsiScript = Join-Path $PSScriptRoot "installer\harvest-files-drive.nsi"
    Write-Host "      Packaging binary: $binExeToPackage" -ForegroundColor Cyan
    Write-Host "      Compiling: $nsiScript (version: $version)" -ForegroundColor Cyan

    & "$makensisExe" "/DPRODUCT_VERSION=$version" "/DBIN_PATH=$binExeToPackage" "$nsiScript"
    if ($LASTEXITCODE -ne 0) {
        Write-Error "NSIS compilation failed with exit code $LASTEXITCODE."
        exit $LASTEXITCODE
    }

    $setupExe = Join-Path $distDir "harvest-files-drive-setup-$version.exe"
    Write-Host "==================================================" -ForegroundColor Green
    Write-Host "Installer created successfully!" -ForegroundColor Green
    Write-Host "  Location: $setupExe" -ForegroundColor Green
    Write-Host "==================================================" -ForegroundColor Green
}