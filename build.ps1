# Windows 11 build script for RustView (Tauri 2) - v0.1.6 three-way separation
#
# Source / build cache / finished product are kept apart:
#   Source (this folder)      : code only, stays small, no target\ inside
#   Build cache (external)    : %LOCALAPPDATA%\rustview-build\target
#                               (CARGO_TARGET_DIR, cargo intermediate files)
#   Finished product (OutDir) : Desktop\rustview-app\ by default
#                               rustview.exe (+ NSIS installer with -Installer)
#
# Usage:
#   .\build.ps1                    build, copy exe to OutDir, launch it
#   .\build.ps1 -NoRun             build + copy, do not launch
#   .\build.ps1 -Installer         build NSIS installer too, copy exe + installer
#                                  (versioned file name) to OutDir, do not launch
#   .\build.ps1 -Installer -Run    as above, then launch the exe
#   .\build.ps1 -OutDir D:\apps    custom finished-product folder
#   .\build.ps1 -Clean             delete external build cache first, then build
#   .\build.ps1 -CleanOldTarget    also delete legacy target\ folders left inside
#                                  the source tree by older versions, then build
#
# Prerequisites: Rust (https://rustup.rs, MSVC toolchain) and Microsoft C++
# Build Tools (Visual Studio Installer -> "Desktop development with C++").
# WebView2 is built into Windows 11. The NSIS installer can only be produced
# on Windows; there is no prebuilt installer in the source zip.
# If PowerShell blocks the script, run once in this window:
#   Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
param(
    [switch]$Installer,
    [switch]$NoRun,
    [switch]$Run,
    [string]$OutDir,
    [switch]$Clean,
    [switch]$CleanOldTarget
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path

# ---- Paths: source / external build cache / finished product ----
if (-not $env:LOCALAPPDATA) { throw 'LOCALAPPDATA is not set; cannot locate external build cache.' }
$buildCache = Join-Path $env:LOCALAPPDATA 'rustview-build\target'
if (-not $OutDir) {
    $desktop = [Environment]::GetFolderPath('Desktop')
    if (-not $desktop) { $desktop = Join-Path $env:USERPROFILE 'Desktop' }
    $OutDir = Join-Path $desktop 'rustview-app'
}
# Resolve -OutDir to an absolute path immediately (relative to the current
# directory) so folder creation, copy and launch all use the same location
# even after Push-Location into src-tauri.
if (-not [System.IO.Path]::IsPathRooted($OutDir)) {
    $OutDir = Join-Path (Get-Location).Path $OutDir
}
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
$version = (Get-Content (Join-Path $root 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json).version
Write-Host "RustView v$version"
Write-Host "  Source       : $root"
Write-Host "  Build cache  : $buildCache"
Write-Host "  Finished in  : $OutDir"

function Remove-TargetDir([string]$Path, [string]$ExpectedLeaf) {
    # Safety: only delete a folder literally named as expected.
    if ((Split-Path -Leaf $Path) -ne $ExpectedLeaf) {
        throw "Refusing to delete unexpected path: $Path"
    }
    if (-not (Test-Path -LiteralPath $Path)) { return }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
        # Junction/symlink: never recurse into it (that would delete the link
        # target's contents). Delete only the link itself; the target folder
        # and everything in it stay untouched.
        Write-Host "$Path is a junction/symlink; deleting only the link, target untouched." -ForegroundColor Yellow
        try {
            [System.IO.Directory]::Delete($Path, $false)
        } catch {
            throw "Refusing to recursively delete junction/symlink $Path (target would be wiped). Remove the link manually, then re-run. ($($_.Exception.Message))"
        }
        Write-Host "Deleted link $Path (target folder untouched)"
        return
    }
    # Nested junctions/symlinks inside the tree: Remove-Item -Recurse could
    # follow them and wipe folders outside the target tree. Scan manually
    # without descending into reparse points, and refuse if any exist.
    $stack = New-Object System.Collections.Stack
    $stack.Push($Path)
    while ($stack.Count -gt 0) {
        $dir = $stack.Pop()
        foreach ($entry in [System.IO.Directory]::GetFileSystemEntries($dir)) {
            $attrs = [System.IO.File]::GetAttributes($entry)
            if ($attrs -band [System.IO.FileAttributes]::ReparsePoint) {
                throw "Refusing to delete $Path : it contains a junction/symlink ($entry) and recursive delete could wipe its target. Remove the link manually, then re-run."
            }
            if ($attrs -band [System.IO.FileAttributes]::Directory) { $stack.Push($entry) }
        }
    }
    Write-Host "Deleting $Path ..."
    Remove-Item -LiteralPath $Path -Recurse -Force
    Write-Host "Deleted  $Path"
}

# ---- Toolchain checks ----
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host 'cargo not found. Install Rust from https://rustup.rs first.' -ForegroundColor Red
    exit 1
}
cargo --version

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$hasMsvc = $false
if (Test-Path $vswhere) {
    $found = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($found) { $hasMsvc = $true }
}
if (-not $hasMsvc -and -not (Get-Command link.exe -ErrorAction SilentlyContinue)) {
    Write-Host 'Microsoft C++ Build Tools not found. Install Visual Studio Build Tools with the "Desktop development with C++" workload, then retry.' -ForegroundColor Red
    Write-Host 'Download: https://visualstudio.microsoft.com/visual-cpp-build-tools/'
    exit 1
}

# Cleanup runs only after toolchain checks pass, so a missing toolchain
# never leaves the user with caches deleted and no way to rebuild.
# ---- Legacy target folders inside the source tree (pre-v0.1.5) ----
$oldTargets = @(
    (Join-Path $root 'target'),
    (Join-Path $root 'src-tauri\target')
) | Where-Object { Test-Path $_ }
if ($oldTargets) {
    if ($CleanOldTarget) {
        foreach ($old in $oldTargets) { Remove-TargetDir $old 'target' }
    } else {
        foreach ($old in $oldTargets) {
            $oldItem = Get-Item -LiteralPath $old -Force
            if ($oldItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
                # Do not measure through a junction/symlink.
                Write-Host "Legacy build folder inside source: $old (junction/symlink, size not measured)" -ForegroundColor Yellow
            } else {
                $bytes = (Get-ChildItem -LiteralPath $old -Recurse -File -ErrorAction SilentlyContinue |
                    Measure-Object -Property Length -Sum).Sum
                $gb = if ($bytes) { [Math]::Round($bytes / 1GB, 2) } else { 0 }
                Write-Host "Legacy build folder inside source: $old ($gb GB)" -ForegroundColor Yellow
            }
        }
        Write-Host 'It is no longer used. Re-run with -CleanOldTarget to delete it, or delete it manually. Your Watch List/settings live in AppData and are not affected.' -ForegroundColor Yellow
    }
}

# ---- External build cache clean (explicit opt-in only) ----
if ($Clean) { Remove-TargetDir $buildCache 'target' }

# Stop a running instance so the exe in OutDir is not locked during copy,
# and wait until it has actually exited before building/copying.
$running = @(Get-Process rustview -ErrorAction SilentlyContinue)
if ($running) {
    $running | Stop-Process -Force
    foreach ($proc in $running) {
        try { $proc.WaitForExit(10000) | Out-Null } catch { }
    }
    $still = @(Get-Process rustview -ErrorAction SilentlyContinue)
    if ($still) {
        throw 'RustView is still running and could not be stopped; close it manually, then re-run (the exe in the output folder would be locked).'
    }
}

# ---- Build with target dir outside the source tree ----
New-Item -ItemType Directory -Force -Path $buildCache | Out-Null
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$prevTargetDir = $env:CARGO_TARGET_DIR
$env:CARGO_TARGET_DIR = $buildCache
try {
    Push-Location (Join-Path $root 'src-tauri')
    try {
        if ($Installer) {
            if (-not (Get-Command cargo-tauri -ErrorAction SilentlyContinue)) {
                Write-Host 'Installing tauri-cli (first time only)...'
                cargo install tauri-cli --version '^2'
                if ($LASTEXITCODE -ne 0) { throw "tauri-cli install failed ($LASTEXITCODE)" }
            }
            # cargo tauri build already compiles the release exe; do not build twice.
            cargo tauri build --bundles nsis
            if ($LASTEXITCODE -ne 0) { throw "cargo tauri build failed ($LASTEXITCODE)" }
        } else {
            cargo build --release
            if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
        }
    } finally {
        Pop-Location
    }

    # ---- Copy finished product out of the build cache ----
    $builtExe = Join-Path $buildCache 'release\rustview.exe'
    if (-not (Test-Path $builtExe)) { throw "Build finished but exe not found: $builtExe" }
    $outExe = Join-Path $OutDir 'rustview.exe'
    try {
        Copy-Item -LiteralPath $builtExe -Destination $outExe -Force
    } catch {
        throw "Failed to copy exe to $outExe : $($_.Exception.Message) (is RustView still running, or is the folder not writable?)"
    }
    Write-Host "Finished exe      : $outExe"

    if ($Installer) {
        $nsisDir = Join-Path $buildCache 'release\bundle\nsis'
        $setup = Get-ChildItem -LiteralPath $nsisDir -Filter '*.exe' -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if (-not $setup) { throw "Installer build finished but no NSIS setup exe found in $nsisDir" }
        $setupName = $setup.Name
        if ($setupName -notmatch [Regex]::Escape($version)) {
            # Derive the architecture from the actual installer file name,
            # else from the environment; if neither tells us, keep the
            # original file name instead of guessing an architecture.
            $arch = $null
            if ($setupName -match '(x64|arm64|x86|i686|aarch64)') {
                $arch = $Matches[1]
            } elseif ($env:PROCESSOR_ARCHITECTURE -eq 'AMD64') {
                $arch = 'x64'
            } elseif ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') {
                $arch = 'arm64'
            } elseif ($env:PROCESSOR_ARCHITECTURE -eq 'x86') {
                $arch = 'x86'
            }
            if ($arch) { $setupName = "RustView_${version}_${arch}-setup.exe" }
        }
        $outSetup = Join-Path $OutDir $setupName
        try {
            Copy-Item -LiteralPath $setup.FullName -Destination $outSetup -Force
        } catch {
            throw "Failed to copy installer to $outSetup : $($_.Exception.Message)"
        }
        Write-Host "Finished installer: $outSetup"
    }
} finally {
    if ($null -eq $prevTargetDir) {
        Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    } else {
        $env:CARGO_TARGET_DIR = $prevTargetDir
    }
}

# Installer mode does not force-launch; normal mode launches unless -NoRun.
$shouldRun = if ($Installer) { $Run -and -not $NoRun } else { -not $NoRun }
if ($shouldRun) { Start-Process $outExe }
