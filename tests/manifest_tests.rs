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
    const REPORT_PATTERN: &str = "~/cvc/YYYY-MM-DD/<report-slug>.md";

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

fn collect_schema_tokens(val: &serde_json::Value, out: &mut std::collections::BTreeSet<String>) {
    match val {
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::Object(props)) = map.get("properties") {
                for key in props.keys() {
                    out.insert(key.clone());
                }
            }
            if let Some(serde_json::Value::Array(enums)) = map.get("enum") {
                for item in enums {
                    if let Some(s) = item.as_str() {
                        out.insert(s.to_string());
                    }
                }
            }
            for child in map.values() {
                collect_schema_tokens(child, out);
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_schema_tokens(item, out);
            }
        }
        _ => {}
    }
}

fn is_snake_case_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.contains('_')
        && !s.starts_with('_')
        && !s.ends_with('_')
        && !s.contains("__")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && s.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
}

fn collect_src_corpus(dir: &Path, out: &mut String) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_src_corpus(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push_str(&std::fs::read_to_string(&path).unwrap());
            out.push('\n');
        }
    }
}

#[test]
fn skill_and_doc_identifiers_match_serialized_code_and_ban_legacy_gate_names() {
    assert_doc_to_code_identifier_sync();
}

#[test]
fn test_doc_to_code_identifier_sync() {
    assert_doc_to_code_identifier_sync();
}

fn assert_doc_to_code_identifier_sync() {
    use std::collections::BTreeSet;

    use crowd_vs_cash::service::{FundamentalContext, TickerDossier, WatchlistScanRow};
    use crowd_vs_cash::stats::{
        ContrarianRegime, CrowdState, EmpiricalFlag, ForensicTrigger, SnapshotDiffReport,
        ValuationState,
    };

    let banned_legacy = [
        "Value-trap gate",
        "Value-Trap Gate",
        "value_trap_gate_active",
        "value_trap_signals",
        "ValueTrapFlag",
        "Value-Trap & Archetype Test",
    ];
    let audited_docs = [
        "skills/expectations-audit/SKILL.md",
        "skills/macro-regime/SKILL.md",
        "rules/AGENTS.md",
    ];

    for rel in audited_docs {
        let content = std::fs::read_to_string(root().join(rel))
            .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));
        for banned in banned_legacy {
            assert!(
                !content.contains(banned),
                "{rel} contains banned legacy string `{banned}`"
            );
        }
    }

    let mut compiled_ids: BTreeSet<String> = BTreeSet::new();
    for schema in [
        serde_json::to_value(schemars::schema_for!(TickerDossier)).unwrap(),
        serde_json::to_value(schemars::schema_for!(FundamentalContext)).unwrap(),
        serde_json::to_value(schemars::schema_for!(WatchlistScanRow)).unwrap(),
        serde_json::to_value(schemars::schema_for!(SnapshotDiffReport)).unwrap(),
    ] {
        collect_schema_tokens(&schema, &mut compiled_ids);
    }
    for flag in EmpiricalFlag::ALL {
        compiled_ids.insert(flag.as_str().to_string());
    }
    for tr in ForensicTrigger::ALL {
        compiled_ids.insert(tr.as_str().to_string());
    }
    for reg in ContrarianRegime::ALL {
        compiled_ids.insert(reg.as_str().to_string());
    }
    for vs in ValuationState::ALL {
        compiled_ids.insert(vs.as_str().to_string());
    }
    for cs in CrowdState::ALL {
        compiled_ids.insert(cs.as_str().to_string());
    }

    let mut src_corpus = String::new();
    collect_src_corpus(&root().join("src"), &mut src_corpus);

    // Check every backticked snake_case identifier across skills and root rules
    // resolves to either a compiled schema/enum identifier or a symbol/string in `src/`.
    for rel in audited_docs {
        let raw = std::fs::read_to_string(root().join(rel))
            .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));

        let mut parts = raw.split('`');
        let _ = parts.next();
        while let Some(span) = parts.next() {
            if is_snake_case_identifier(span) {
                let in_compiled = compiled_ids.contains(span);
                let in_src = src_corpus.contains(span);
                assert!(
                    in_compiled || in_src,
                    "{rel} references unknown/stale identifier `{span}` not found in compiled schemas, typed enums, or src/"
                );
            }
            let _ = parts.next();
        }
    }
}

#[test]
fn rules_and_skills_preserve_provenance_without_legacy_prose_clamps() {
    let audited_docs = [
        "rules/AGENTS.md",
        "skills/expectations-audit/SKILL.md",
        "skills/macro-regime/SKILL.md",
    ];
    let required_invariants = [
        "Why the Crowd Could Be Right",
        "mandatory_disclosures",
        "falsification_anchors",
        "allowed_verdicts",
        "confidence_cap",
        "\"no data\"",
        "\"no red flags\"",
    ];
    let banned_prose_clamps = [
        "two hundred eighty",
        "three hundred to four hundred fifty",
        "under twenty-five",
        "under twenty",
        "zero repeated table decimals",
        "without repeating any decimal",
        "obey per-section length caps",
    ];

    for rel in audited_docs {
        let text = std::fs::read_to_string(root().join(rel))
            .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));
        for req in required_invariants {
            assert!(
                text.contains(req),
                "{rel} missing required provenance/hygiene invariant `{req}`"
            );
        }
        for clamp in banned_prose_clamps {
            assert!(
                !text.contains(clamp),
                "{rel} re-introduced legacy prose clamp `{clamp}`"
            );
        }
    }

    let rules = std::fs::read_to_string(root().join("rules/AGENTS.md"))
        .expect("rules/AGENTS.md must exist");
    for leak in [
        "Form 4",
        "10b5-1",
        "FINRA",
        "CFTC COT",
        "sbc_adj_fcf_ttm_usd",
        "fcf_yield_ttm_pct",
        "level_band",
    ] {
        assert!(
            !rules.contains(leak),
            "rules/AGENTS.md must stay cross-skill; found single-skill leak `{leak}`"
        );
    }

    let equity_skill = std::fs::read_to_string(root().join("skills/expectations-audit/SKILL.md"))
        .expect("skills/expectations-audit/SKILL.md must exist");
    for term in [
        "FINRA daily short volume (not short interest)",
        "analyst buy rating",
    ] {
        assert!(
            equity_skill.contains(term),
            "skills/expectations-audit/SKILL.md missing required terminology `{term}`"
        );
    }

    let macro_skill = std::fs::read_to_string(root().join("skills/macro-regime/SKILL.md"))
        .expect("skills/macro-regime/SKILL.md must exist");
    assert!(
        macro_skill.contains("level_band"),
        "skills/macro-regime/SKILL.md missing `level_band` semantics guard"
    );
}
