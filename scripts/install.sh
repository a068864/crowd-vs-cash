#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
echo "Building and installing cvc from $REPO_ROOT ..."
(cd "$REPO_ROOT" && cargo install --path . --force)

DATA_DIR="${CVC_DATA_DIR:-$HOME/.crowd-vs-cash}"
mkdir -p "$DATA_DIR"
chmod 700 "$DATA_DIR"
cat > "$DATA_DIR/.env.example" <<'EOF'
# Required by SEC EDGAR and Wikimedia REST APIs (replace with your real contact)
SEC_USER_AGENT="CrowdVsCash/0.1 (your-email@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (https://github.com/you/crowd-vs-cash; your-email@example.com)"

# Optional free-tier enhancers (uncomment when desired)
# Finnhub (https://finnhub.io/register): analyst ratings, earnings estimates/surprises, quotes, valuation ratios, company news
# FINNHUB_API_KEY=""
# FRED (https://fred.stlouisfed.org/docs/api/api_key.html): macro rates, credit, inflation, labor, financial conditions, liquidity
# FRED_API_KEY=""
EOF
chmod 600 "$DATA_DIR/.env.example"

if [ ! -f "$DATA_DIR/.env" ]; then
  cp "$DATA_DIR/.env.example" "$DATA_DIR/.env"
  chmod 600 "$DATA_DIR/.env"
  echo "Created $DATA_DIR/.env — edit SEC_USER_AGENT and WIKI_USER_AGENT with your contact info."
fi

AGY_PLUGINS="$HOME/.gemini/config/plugins"
PLUGIN_DEST="$AGY_PLUGINS/crowd-vs-cash"
mkdir -p "$AGY_PLUGINS"
if [ -L "$PLUGIN_DEST" ] && [ "$(readlink "$PLUGIN_DEST")" = "$REPO_ROOT" ]; then
  rm "$PLUGIN_DEST"
fi
if [ ! -e "$PLUGIN_DEST" ]; then
  mkdir -p "$PLUGIN_DEST"
fi
if [ -d "$PLUGIN_DEST" ] && [ ! -L "$PLUGIN_DEST" ]; then
  for item in plugin.json mcp.json .mcp.json .claude-plugin gemini-extension.json rules skills README.md README.zh-CN.md README.zh-TW.md cvc_banner.jpg cvc_architecture.png; do
    if [ -e "$REPO_ROOT/$item" ] && [ ! -e "$PLUGIN_DEST/$item" ] && [ ! -L "$PLUGIN_DEST/$item" ]; then
      ln -s "$REPO_ROOT/$item" "$PLUGIN_DEST/$item"
    fi
  done
  echo "Linked Antigravity plugin files in $PLUGIN_DEST (repository target/ and .git/ excluded)"
else
  echo "Skipped existing Antigravity plugin destination: $PLUGIN_DEST"
fi

echo ""
echo "Installation complete! Cross-harness registration quick reference:"
echo "  Antigravity : Automatically discovered at $AGY_PLUGINS/crowd-vs-cash"
echo "  Claude Code : claude plugin add \"$REPO_ROOT\""
echo "  Gemini CLI  : gemini extensions link \"$REPO_ROOT\""
echo "  Codex / MCP : codex mcp add crowd-vs-cash -- cvc mcp"
echo "  Cursor      : Copy mcp.json entry into ~/.cursor/mcp.json"
