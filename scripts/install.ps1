$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
Write-Host "Building and installing cvc from $RepoRoot ..."

# Stop any running cvc MCP server so Windows allows overwriting cvc.exe
$running = Get-Process -Name cvc -ErrorAction SilentlyContinue
if ($running) {
    Write-Host "Stopping running cvc process(es) before reinstalling..."
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 300
}

Push-Location $RepoRoot
try {
    cargo install --path . --force
    if ($LASTEXITCODE -ne 0) {
        throw "cargo install failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

# Create local config directory & .env template if missing
$DataDir = Join-Path $env:USERPROFILE ".crowd-vs-cash"
if (-not (Test-Path $DataDir)) {
    New-Item -ItemType Directory -Path $DataDir | Out-Null
}
$EnvExample = Join-Path $DataDir ".env.example"
@"
# Required by SEC EDGAR and Wikimedia REST APIs (replace with your real contact)
SEC_USER_AGENT="CrowdVsCash/0.1 (your-email@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (https://github.com/you/crowd-vs-cash; your-email@example.com)"

# Optional free-tier enhancers (uncomment when desired)
# Finnhub (https://finnhub.io/register): analyst ratings, earnings estimates/surprises, quotes, company news
# FINNHUB_API_KEY=""
# FRED_API_KEY=""
# TIINGO_API_KEY=""
# SERPAPI_API_KEY=""
"@ | Set-Content -Path $EnvExample -Encoding UTF8

$EnvFile = Join-Path $DataDir ".env"
if (-not (Test-Path $EnvFile)) {
    Copy-Item $EnvExample $EnvFile
    Write-Host "Created $EnvFile — edit SEC_USER_AGENT and WIKI_USER_AGENT with your contact info."
}

# Stage only plugin files (excluding target/, .git/, src/) and install via agy CLI
$StageDir = Join-Path ([System.IO.Path]::GetTempPath()) "crowd-vs-cash-plugin-stage"
if (Test-Path $StageDir) { Remove-Item $StageDir -Recurse -Force }
New-Item -ItemType Directory -Path $StageDir | Out-Null
foreach ($item in @('plugin.json','mcp.json','mcp_config.json','.mcp.json','.claude-plugin','gemini-extension.json','rules','skills','README.md')) {
    $src = Join-Path $RepoRoot $item
    if (Test-Path $src) {
        Copy-Item $src -Destination (Join-Path $StageDir $item) -Recurse -Force
    }
}
$PluginDest = Join-Path $env:USERPROFILE ".gemini\config\plugins\crowd-vs-cash"
try {
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        agy plugin install $StageDir
        $agyExit = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prevPref
    }
    if ($agyExit -ne 0) {
        if (Test-Path $PluginDest) {
            Write-Host "agy plugin install could not rename locked plugin directory; updating files in place at $PluginDest ..."
            Copy-Item (Join-Path $StageDir "*") -Destination $PluginDest -Recurse -Force
        } else {
            throw "agy plugin install failed with exit code $agyExit (close Antigravity and retry)"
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
