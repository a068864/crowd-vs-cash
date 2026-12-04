$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
Write-Host "Building and installing cvc from $RepoRoot ..."
Push-Location $RepoRoot
try {
    cargo install --path .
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
try {
    agy plugin install $StageDir
} finally {
    Remove-Item $StageDir -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "Installation complete! Cross-harness registration quick reference:"
Write-Host "  Antigravity : Installed via `agy plugin install` to ~/.gemini/config/plugins/crowd-vs-cash"
Write-Host "  Claude Code : claude plugin add `"$RepoRoot`""
Write-Host "  Gemini CLI  : gemini extensions link `"$RepoRoot`""
Write-Host "  Codex / MCP : codex mcp add crowd-vs-cash -- cvc mcp"
Write-Host "  Cursor      : Copy mcp.json entry into ~/.cursor/mcp.json"
