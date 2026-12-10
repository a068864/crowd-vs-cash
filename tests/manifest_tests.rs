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

#[test]
fn skill_manifests_and_report_persistence_parity() {
    const EXPECTED_SKILLS: [&str; 2] = ["expectations-audit", "macro-regime"];
    let stale_names = [
        ["contrarian", "scan"].join("-"),
        ["macro", "explain"].join("-"),
    ];
    const REPORT_PATTERN: &str = "docs/YYYY-MM-DD/<report-slug>.md";

    let assert_no_stale = |label: &str, text: &str| {
        for stale in &stale_names {
            assert!(
                !text.contains(stale.as_str()),
                "{label} still contains stale skill name `{stale}`"
            );
        }
    };

    let mut actual_dirs: Vec<String> = std::fs::read_dir(root().join("skills"))
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            assert!(
                entry.file_type().unwrap().is_dir(),
                "unexpected non-directory in skills/: {:?}",
                entry.path()
            );
            entry.file_name().to_string_lossy().into_owned()
        })
        .collect();
    actual_dirs.sort();
    assert_eq!(actual_dirs, EXPECTED_SKILLS, "skills/ directories");

    for skill in EXPECTED_SKILLS {
        let rel = format!("skills/{skill}/SKILL.md");
        let text = std::fs::read_to_string(root().join(&rel)).unwrap();
        let frontmatter = text
            .strip_prefix("---\n")
            .or_else(|| text.strip_prefix("---\r\n"))
            .and_then(|rest| rest.split("\n---").next())
            .unwrap_or_else(|| panic!("{rel} missing YAML frontmatter"));
        let declared_name = frontmatter
            .lines()
            .find_map(|line| line.trim().strip_prefix("name:"))
            .map(str::trim)
            .unwrap_or_else(|| panic!("{rel} missing frontmatter `name`"));
        assert_eq!(declared_name, skill, "{rel} frontmatter name");
        assert!(
            text.contains(REPORT_PATTERN),
            "{rel} missing `{REPORT_PATTERN}` persistence requirement"
        );
        assert!(
            !text.contains("references/"),
            "{rel} still contains fragile Level-2 `references/` link"
        );
        assert_no_stale(&rel, &text);
    }

    let rules_text = std::fs::read_to_string(root().join("rules/AGENTS.md")).unwrap();
    assert!(
        rules_text.contains(REPORT_PATTERN),
        "rules/AGENTS.md missing `{REPORT_PATTERN}` persistence requirement"
    );
    assert_no_stale("rules/AGENTS.md", &rules_text);

    for rel in [
        "plugin.json",
        ".claude-plugin/plugin.json",
        "gemini-extension.json",
    ] {
        let manifest = read_json(rel);
        let desc = manifest["description"].as_str().unwrap();
        for skill in EXPECTED_SKILLS {
            assert!(
                desc.contains(skill),
                "{rel} description missing skill `{skill}`"
            );
        }
        assert_no_stale(rel, desc);
    }

    for rel in ["README.md", "README.zh-CN.md", "README.zh-TW.md"] {
        let text = std::fs::read_to_string(root().join(rel)).unwrap();
        for skill in EXPECTED_SKILLS {
            let expected_path = format!("skills/{skill}/SKILL.md");
            assert!(
                text.contains(&expected_path),
                "{rel} missing `{expected_path}`"
            );
        }
        assert_no_stale(rel, &text);
    }
}

#[test]
fn skill_mcp_tool_and_epistemic_invariant_parity() {
    let legacy_tools = [
        "analyze_ticker",
        "get_fundamental_forensics",
        "sync_and_status",
        "manage_watchlist",
        "search_prediction_markets",
        "link_prediction_market",
        "get_ticker_diff",
        "get_watchlist_diff",
        "`macro_regime(",
        " macro_regime(",
    ];

    for (rel, expected_tools) in [
        (
            "skills/expectations-audit/SKILL.md",
            &[
                "get_dossier",
                "get_filing_diff",
                "scan_watchlist",
                "get_macro_regime",
                "sync_ticker",
            ][..],
        ),
        (
            "skills/macro-regime/SKILL.md",
            &["get_macro_regime", "sync_ticker"][..],
        ),
    ] {
        let text = std::fs::read_to_string(root().join(rel)).unwrap();
        assert!(
            text.contains("Local-First Isolation"),
            "{rel} missing Local-First Isolation invariant"
        );
        for tag in ["[CONFIRMED:", "[ESTIMATED:", "[INFERRED:"] {
            assert!(text.contains(tag), "{rel} missing provenance tag `{tag}`");
        }
        for tool in expected_tools {
            assert!(
                text.contains(tool),
                "{rel} missing active MCP tool `{tool}`"
            );
        }
        for legacy in legacy_tools {
            assert!(
                !text.contains(legacy),
                "{rel} still contains removed MCP tool `{legacy}`"
            );
        }
    }
}
