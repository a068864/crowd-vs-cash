#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
echo "Building and installing cvc from $REPO_ROOT ..."
(cd "$REPO_ROOT" && cargo install --path . --force)

DATA_DIR="$HOME/.crowd-vs-cash"
mkdir -p "$DATA_DIR"
chmod 700 "$DATA_DIR"
cat > "$DATA_DIR/.env.example" <<'EOF'
# Required by SEC EDGAR and Wikimedia REST APIs (replace with your real contact)
SEC_USER_AGENT="CrowdVsCash/0.1 (your-email@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (https://github.com/you/crowd-vs-cash; your-email@example.com)"

# Optional free-tier enhancers (uncomment when desired)
# Finnhub (https://finnhub.io/register): analyst ratings, earnings estimates/surprises, quotes, valuation ratios, company news
# FINNHUB_API_KEY=""
# CVC_ENABLE_SEEKING_ALPHA=1
EOF
chmod 600 "$DATA_DIR/.env.example"

if [ ! -f "$DATA_DIR/.env" ]; then
  cp "$DATA_DIR/.env.example" "$DATA_DIR/.env"
  chmod 600 "$DATA_DIR/.env"
  echo "Created $DATA_DIR/.env — edit SEC_USER_AGENT and WIKI_USER_AGENT with your contact info."
fi

AGY_PLUGINS="$HOME/.gemini/config/plugins"
mkdir -p "$AGY_PLUGINS"
if [ ! -e "$AGY_PLUGINS/crowd-vs-cash" ]; then
  ln -s "$REPO_ROOT" "$AGY_PLUGINS/crowd-vs-cash"
  echo "Linked Antigravity plugin: $AGY_PLUGINS/crowd-vs-cash -> $REPO_ROOT"
fi

echo ""
echo "Installation complete! Cross-harness registration quick reference:"
echo "  Antigravity : Automatically discovered at $AGY_PLUGINS/crowd-vs-cash"
echo "  Claude Code : claude plugin add \"$REPO_ROOT\""
echo "  Gemini CLI  : gemini extensions link \"$REPO_ROOT\""
echo "  Codex / MCP : codex mcp add crowd-vs-cash -- cvc mcp"
echo "  Cursor      : Copy mcp.json entry into ~/.cursor/mcp.json"
