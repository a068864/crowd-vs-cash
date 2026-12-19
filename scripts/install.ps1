$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
Write-Host "Building and installing cvc from $RepoRoot ..."

# Stop any running cargo-installed cvc MCP server so Windows allows overwriting cvc.exe
$CargoCvcPath = Join-Path $env:USERPROFILE ".cargo\bin\cvc.exe"
$running = Get-Process -Name cvc -ErrorAction SilentlyContinue | Where-Object {
    $_.Path -and ($_.Path -ieq $CargoCvcPath)
}
if ($running) {
    Write-Host "Stopping running cvc process(es) before reinstalling..."
    foreach ($proc in $running) {
        $null = $proc.CloseMainWindow()
    }
    Start-Sleep -Milliseconds 300
    $stillRunning = Get-Process -Name cvc -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -and ($_.Path -ieq $CargoCvcPath)
    }
    if ($stillRunning) {
        $stillRunning | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300
    }
}

Push-Location $RepoRoot
try {
    # Auto-detect MSVC vs MinGW GNU toolchain on Windows
    $hasCl = $null -ne (Get-Command cl.exe -ErrorAction SilentlyContinue)
    if (-not $hasCl) {
        $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
        if (Test-Path $vswhere) {
            $vcPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2>$null
            if ($vcPath) { $hasCl = $true }
        }
    }

    $cargoArgs = @("install", "--path", ".", "--force")
    if (-not $hasCl) {
        $hasGcc = $null -ne (Get-Command gcc.exe -ErrorAction SilentlyContinue)
        $toolchains = (& rustup toolchain list 2>$null) -join "`n"
        $targets = (& rustup target list --installed 2>$null) -join "`n"
        if ($hasGcc -and ($toolchains -match "stable-x86_64-pc-windows-gnu")) {
            Write-Host "MSVC cl.exe not found; using installed MinGW toolchain (stable-x86_64-pc-windows-gnu)..."
            $cargoArgs = @("+stable-x86_64-pc-windows-gnu") + $cargoArgs
        } elseif ($hasGcc -and ($targets -match "x86_64-pc-windows-gnu")) {
            Write-Host "MSVC cl.exe not found; using installed GNU target (x86_64-pc-windows-gnu)..."
            $cargoArgs += @("--target", "x86_64-pc-windows-gnu")
        } elseif ($hasGcc) {
            Write-Host "MSVC cl.exe not found, gcc detected; installing Rust GNU toolchain..."
            & rustup toolchain install stable-x86_64-pc-windows-gnu
            if ($LASTEXITCODE -ne 0) {
                throw "failed to install stable-x86_64-pc-windows-gnu toolchain"
            }
            $cargoArgs = @("+stable-x86_64-pc-windows-gnu") + $cargoArgs
        } else {
            throw "No C compiler found (MSVC cl.exe or MinGW gcc.exe required for ring & bundled SQLite). Install Visual Studio C++ Build Tools or WinLibs MinGW (winget install BrechtSanders.WinLibs.POSIX.MSVCRT) and retry."
        }
    }

    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo install failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

# Create local config directory & .env template if missing
$DataDir = if ($env:CVC_DATA_DIR) { $env:CVC_DATA_DIR } else { Join-Path $env:USERPROFILE ".crowd-vs-cash" }
$CurrentUser = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
if (-not (Test-Path $DataDir)) {
    New-Item -ItemType Directory -Path $DataDir | Out-Null
}
& icacls $DataDir /inheritance:r /grant:r "${CurrentUser}:(OI)(CI)(F)" | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw "failed to restrict permissions on $DataDir"
}

$EnvExample = Join-Path $DataDir ".env.example"
$RepoEnvExample = Join-Path $RepoRoot ".env.example"
if (Test-Path $RepoEnvExample) {
    Copy-Item $RepoEnvExample $EnvExample -Force
} else {
    $EnvExampleContent = @"
# Required by SEC EDGAR and Wikimedia APIs (replace placeholder email with your own)
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# Optional API keys (free tiers)
# FINNHUB_API_KEY=""
# FRED_API_KEY=""

# Storage & Cache TTLs (optional)
# CVC_DATA_DIR="~/.crowd-vs-cash"
# CVC_DB_PATH="~/.crowd-vs-cash/data.db"
# CVC_MAX_CACHE_AGE_HOURS=24
# CVC_MAX_SEC_CACHE_AGE_HOURS=168

# CLI Display & Diagnostics (optional)
# CVC_LOG="warn"
# CVC_NO_BANNER=0
# NO_COLOR=0
# CLICOLOR=1
# CLICOLOR_FORCE=0
# COLUMNS=116
"@
    [System.IO.File]::WriteAllText($EnvExample, $EnvExampleContent, [System.Text.UTF8Encoding]::new($false))
}

$EnvFile = Join-Path $DataDir ".env"
if (-not (Test-Path $EnvFile)) {
    Copy-Item $EnvExample $EnvFile
    Write-Host "Created $EnvFile — edit SEC_USER_AGENT and WIKI_USER_AGENT with your contact info."
}
& icacls $EnvFile /inheritance:r /grant:r "${CurrentUser}:(R,W)" | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw "failed to restrict permissions on $EnvFile"
}

# Stage only plugin files (excluding target/, .git/, src/) in a unique temp folder and install via agy CLI
$StageSuffix = [System.IO.Path]::GetRandomFileName()
$StageDir = Join-Path ([System.IO.Path]::GetTempPath()) "crowd-vs-cash-plugin-stage-$StageSuffix"
New-Item -ItemType Directory -Path $StageDir | Out-Null
foreach ($item in @('plugin.json','mcp.json','.mcp.json','.claude-plugin','gemini-extension.json','rules','skills','README.md','README.zh-CN.md','README.zh-TW.md','cvc_banner.jpg')) {
    $src = Join-Path $RepoRoot $item
    if (Test-Path $src) {
        Copy-Item $src -Destination (Join-Path $StageDir $item) -Recurse -Force
    }
}
$PluginDest = Join-Path $env:USERPROFILE ".gemini\config\plugins\crowd-vs-cash"
try {
    if (-not (Get-Command agy -ErrorAction SilentlyContinue)) {
        Write-Warning "agy CLI was not found on PATH; skipping Antigravity plugin install. Install Antigravity or register `cvc mcp` manually."
    } else {
        $prevPref = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try {
            agy plugin install $StageDir
            $agySucceeded = $?
        } finally {
            $ErrorActionPreference = $prevPref
        }
        if (-not $agySucceeded) {
            if (Test-Path $PluginDest) {
                Write-Host "agy plugin install could not rename locked plugin directory; updating files in place at $PluginDest ..."
                Copy-Item (Join-Path $StageDir "*") -Destination $PluginDest -Recurse -Force
            } else {
                throw "agy plugin install failed (close Antigravity and retry)"
            }
        }
    }
} finally {
    Remove-Item $StageDir -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "Installation complete! Cross-harness registration quick reference:"
Write-Host "  Antigravity : Installed to ~/.gemini/config/plugins/crowd-vs-cash"
Write-Host "  Claude Code : claude plugin add `"$RepoRoot`""
Write-Host "  Gemini CLI  : gemini extensions link `"$RepoRoot`""
Write-Host "  Codex / MCP : codex mcp add crowd-vs-cash -- cvc mcp"
Write-Host "  Cursor      : Copy mcp.json entry into ~/.cursor/mcp.json"
