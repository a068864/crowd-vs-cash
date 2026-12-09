#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Drift guard: the four distribution manifests must agree on package identity,
//! and the two MCP server declarations must stay in lockstep.

use std::path::Path;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read_json(rel: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(root().join(rel)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// name/version from the [package] section of Cargo.toml (no toml dependency needed).
fn cargo_package_field(field: &str) -> String {
    let text = std::fs::read_to_string(root().join("Cargo.toml")).unwrap();
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package && let Some(rest) = line.strip_prefix(&format!("{field} = ")) {
            // tolerate trailing comments and either quote style
            let value = rest.split('#').next().unwrap().trim();
            return value.trim_matches(['"', '\'']).to_string();
        }
    }
    panic!("Cargo.toml [package] has no {field}");
}

#[test]
fn manifest_identity_parity() {
    let name = cargo_package_field("name");
    let version = cargo_package_field("version");
    for rel in [
        "plugin.json",
        ".claude-plugin/plugin.json",
        "gemini-extension.json",
    ] {
        let manifest = read_json(rel);
        assert_eq!(manifest["name"].as_str(), Some(name.as_str()), "{rel} name");
        assert_eq!(
            manifest["version"].as_str(),
            Some(version.as_str()),
            "{rel} version"
        );
    }
    // The three plugin manifests also share description and license verbatim.
    let reference = read_json("plugin.json");
    for rel in [".claude-plugin/plugin.json", "gemini-extension.json"] {
        let manifest = read_json(rel);
        for field in ["description", "license"] {
            assert_eq!(manifest[field], reference[field], "{rel} {field}");
        }
    }
}

#[test]
fn mcp_server_config_parity() {
    let dot_mcp = read_json(".mcp.json");
    let mcp = read_json("mcp.json");
    let gemini = read_json("gemini-extension.json");
    let ref_cfg = &dot_mcp["mcpServers"]["crowd-vs-cash"];
    assert_eq!(ref_cfg["command"].as_str(), Some("cvc"));
    assert_eq!(ref_cfg["args"][0].as_str(), Some("mcp"));
    assert_eq!(
        mcp["mcpServers"]["crowd-vs-cash"]["type"].as_str(),
        Some("stdio")
    );

    for (label, cfg) in [
        ("mcp.json", &mcp["mcpServers"]["crowd-vs-cash"]),
        (
            "gemini-extension.json",
            &gemini["mcpServers"]["crowd-vs-cash"],
        ),
    ] {
        for field in ["command", "args", "env"] {
            assert_eq!(cfg[field], ref_cfg[field], "{label} mcp server {field}");
        }
    }
}
