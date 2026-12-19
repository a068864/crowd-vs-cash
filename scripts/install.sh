#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
echo "Building and installing cvc from $REPO_ROOT ..."
(cd "$REPO_ROOT" && cargo install --path . --force)

DATA_DIR="${CVC_DATA_DIR:-$HOME/.crowd-vs-cash}"
mkdir -p "$DATA_DIR"
chmod 700 "$DATA_DIR"
if [ -f "$REPO_ROOT/.env.example" ]; then
  cp "$REPO_ROOT/.env.example" "$DATA_DIR/.env.example"
else
  cat > "$DATA_DIR/.env.example" <<'EOF'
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
EOF
fi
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
  for item in plugin.json mcp.json .mcp.json .claude-plugin gemini-extension.json rules skills README.md README.zh-CN.md README.zh-TW.md cvc_banner.jpg; do
    if [ -e "$REPO_ROOT/$item" ] && { [ ! -e "$PLUGIN_DEST/$item" ] || [ -L "$PLUGIN_DEST/$item" ]; }; then
      ln -sfn "$REPO_ROOT/$item" "$PLUGIN_DEST/$item"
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
