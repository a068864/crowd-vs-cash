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
    let ref_desc = reference["description"]
        .as_str()
        .expect("plugin.json description must be a string");
    for source in [
        "SEC EDGAR",
        "FRED",
        "US Treasury",
        "CFTC COT",
        "FINRA",
        "Yahoo Finance",
        "Kalshi",
        "Polymarket",
    ] {
        assert!(
            ref_desc.contains(source),
            "plugin.json description missing upstream data source `{source}`"
        );
    }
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
    assert_eq!(ref_cfg["type"].as_str(), Some("stdio"), ".mcp.json type");
    assert_eq!(
        ref_cfg["command"].as_str(),
        Some("cvc"),
        ".mcp.json command"
    );
    assert_eq!(ref_cfg["args"][0].as_str(), Some("mcp"), ".mcp.json args");

    for (label, cfg) in [
        ("mcp.json", &mcp["mcpServers"]["crowd-vs-cash"]),
        (
            "gemini-extension.json",
            &gemini["mcpServers"]["crowd-vs-cash"],
        ),
    ] {
        assert_eq!(
            cfg, ref_cfg,
            "{label} mcpServers.crowd-vs-cash must match .mcp.json"
        );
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
            if let Some(serde_json::Value::String(c)) = map.get("const") {
                out.insert(c.clone());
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

fn is_lower_wire_token(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('_')
        && !s.ends_with('_')
        && !s.contains("__")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && s.bytes().any(|b| b.is_ascii_lowercase())
}

#[derive(Debug, Clone)]
enum ArgConstraint {
    Enum(std::collections::BTreeSet<String>),
    Bool,
    Free,
}

fn parse_arg_constraint(prop_obj: &serde_json::Value) -> ArgConstraint {
    if let Some(arr) = prop_obj.get("enum").and_then(serde_json::Value::as_array) {
        let vals = arr
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        return ArgConstraint::Enum(vals);
    }
    if prop_obj.get("type").and_then(serde_json::Value::as_str) == Some("boolean")
        || prop_obj
            .get("type")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|arr| arr.iter().any(|t| t.as_str() == Some("boolean")))
    {
        return ArgConstraint::Bool;
    }
    if let Some(any_of) = prop_obj.get("anyOf").and_then(serde_json::Value::as_array) {
        for branch in any_of {
            if let Some(arr) = branch.get("enum").and_then(serde_json::Value::as_array) {
                let vals = arr
                    .iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect();
                return ArgConstraint::Enum(vals);
            }
            if branch.get("type").and_then(serde_json::Value::as_str) == Some("boolean") {
                return ArgConstraint::Bool;
            }
        }
    }
    ArgConstraint::Free
}

fn build_tool_arg_schemas() -> (
    std::collections::BTreeMap<String, std::collections::BTreeMap<String, ArgConstraint>>,
    std::collections::BTreeMap<String, ArgConstraint>,
) {
    use std::collections::BTreeMap;

    let mut per_tool: BTreeMap<String, BTreeMap<String, ArgConstraint>> = BTreeMap::new();
    let mut merged: BTreeMap<String, ArgConstraint> = BTreeMap::new();
    for tool in crowd_vs_cash::mcp::list_tools_for_test() {
        let mut tool_args = BTreeMap::new();
        if let Some(props) = tool
            .input_schema
            .get("properties")
            .and_then(serde_json::Value::as_object)
        {
            for (k, v) in props {
                let c = parse_arg_constraint(v);
                tool_args.insert(k.clone(), c.clone());
                match merged.get_mut(k) {
                    Some(ArgConstraint::Enum(existing)) => {
                        if let ArgConstraint::Enum(more) = &c {
                            existing.extend(more.iter().cloned());
                        } else {
                            *merged.get_mut(k).unwrap() = ArgConstraint::Free;
                        }
                    }
                    Some(ArgConstraint::Bool) => {
                        if !matches!(c, ArgConstraint::Bool) {
                            *merged.get_mut(k).unwrap() = ArgConstraint::Free;
                        }
                    }
                    Some(ArgConstraint::Free) => {}
                    None => {
                        merged.insert(k.clone(), c);
                    }
                }
            }
        }
        per_tool.insert(tool.name.to_string(), tool_args);
    }
    (per_tool, merged)
}

fn validate_arg_value(constraint: &ArgConstraint, raw_val: &str) -> bool {
    let val = raw_val.trim().trim_matches('"');
    match constraint {
        ArgConstraint::Enum(allowed) => allowed.contains(val),
        ArgConstraint::Bool => matches!(val, "true" | "false"),
        ArgConstraint::Free => !val.is_empty(),
    }
}

fn build_mcp_wire_identifier_set() -> std::collections::BTreeSet<String> {
    use std::collections::BTreeSet;

    use crowd_vs_cash::db::repo::LinkBasis;
    use crowd_vs_cash::stats::{
        ConfidenceCap, ContrarianRegime, CopperGoldStance, CrowdState, DiffSeverity, EmpiricalFlag,
        ForensicTrigger, InsiderRegime, IssuerClass, MetricStatus, NtFilingState,
        PeSuppressionReason, PeriodBasis, RefinancingTier, SahmLaborStatus,
        TransmissionStageState, TriageBucket, ValuationState,
    };

    let mut wire_ids: BTreeSet<String> = BTreeSet::new();

    // (a) Compiled MCP wire JsonSchema property names & CompactTable column headers
    for schema in crowd_vs_cash::mcp::wire_output_schemas_for_test()
        .expect("MCP wire output schemas must serialize")
    {
        collect_schema_tokens(&schema, &mut wire_ids);
    }
    for col in crowd_vs_cash::mcp::wire_compact_table_columns_for_test() {
        wire_ids.insert(col.to_string());
    }

    // (b) MCP tool names & inputSchema parameter/enum names
    for tool in crowd_vs_cash::mcp::list_tools_for_test() {
        wire_ids.insert(tool.name.to_string());
        let input_schema =
            serde_json::to_value(&tool.input_schema).expect("MCP tool input_schema must serialize");
        collect_schema_tokens(&input_schema, &mut wire_ids);
    }

    // (c) Serialized enum variant strings & exact MCP wire literals
    for flag in EmpiricalFlag::ALL {
        wire_ids.insert(flag.as_str().to_string());
    }
    for tr in ForensicTrigger::ALL {
        wire_ids.insert(tr.as_str().to_string());
    }
    for reg in ContrarianRegime::ALL {
        wire_ids.insert(reg.as_str().to_string());
    }
    for vs in ValuationState::ALL {
        wire_ids.insert(vs.as_str().to_string());
    }
    for cs in CrowdState::ALL {
        wire_ids.insert(cs.as_str().to_string());
    }
    for schema in [
        serde_json::to_value(schemars::schema_for!(InsiderRegime)).unwrap(),
        serde_json::to_value(schemars::schema_for!(TriageBucket)).unwrap(),
        serde_json::to_value(schemars::schema_for!(IssuerClass)).unwrap(),
        serde_json::to_value(schemars::schema_for!(RefinancingTier)).unwrap(),
        serde_json::to_value(schemars::schema_for!(PeSuppressionReason)).unwrap(),
        serde_json::to_value(schemars::schema_for!(MetricStatus)).unwrap(),
        serde_json::to_value(schemars::schema_for!(ConfidenceCap)).unwrap(),
        serde_json::to_value(schemars::schema_for!(LinkBasis)).unwrap(),
        serde_json::to_value(schemars::schema_for!(NtFilingState)).unwrap(),
        serde_json::to_value(schemars::schema_for!(DiffSeverity)).unwrap(),
        serde_json::to_value(schemars::schema_for!(PeriodBasis)).unwrap(),
        serde_json::to_value(schemars::schema_for!(CopperGoldStance)).unwrap(),
        serde_json::to_value(schemars::schema_for!(SahmLaborStatus)).unwrap(),
        serde_json::to_value(schemars::schema_for!(TransmissionStageState)).unwrap(),
    ] {
        collect_schema_tokens(&schema, &mut wire_ids);
    }
    for lit in crowd_vs_cash::mcp::wire_vocabulary_for_test() {
        wire_ids.insert(lit.to_string());
    }

    wire_ids
}

fn is_non_wire_allowlisted_token(tok: &str) -> bool {
    matches!(
        tok,
        "cvc"
            | "payload"
            | "pp"
            | "bps"
            | "days"
            | "4w"
            | "5y"
            | "90d"
            | "10d"
            | "3d"
            | "24h"
            | "true"
            | "false"
            | "null"
    )
}

fn unknown_doc_identifiers(
    raw: &str,
    wire_ids: &std::collections::BTreeSet<String>,
) -> Vec<String> {
    let (per_tool, merged) = build_tool_arg_schemas();
    unknown_doc_wire_tokens(raw, wire_ids, &per_tool, &merged)
}

fn unknown_doc_wire_tokens(
    raw: &str,
    wire_ids: &std::collections::BTreeSet<String>,
    per_tool: &std::collections::BTreeMap<
        String,
        std::collections::BTreeMap<String, ArgConstraint>,
    >,
    merged: &std::collections::BTreeMap<String, ArgConstraint>,
) -> Vec<String> {
    let mut unknown = Vec::new();
    let mut parts = raw.split('`');
    let _ = parts.next();
    while let Some(span) = parts.next() {
        let trimmed = span.trim();
        let mut handled = false;

        // 1. Tool call invocation: tool_name(arg1, key=val, ...)
        if let Some((head, rest)) = trimmed.split_once('(')
            && let Some(inner) = rest.strip_suffix(')')
            && let Some(tool_args) = per_tool.get(head.trim())
        {
            handled = true;
            for item in inner.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some((k, v)) = item.split_once('=') {
                    let key = k.trim();
                    let Some(constraint) = tool_args.get(key) else {
                        unknown.push(format!("{head}.{key}"));
                        continue;
                    };
                    if !validate_arg_value(constraint, v) {
                        unknown.push(format!("{head}.{key}={}", v.trim()));
                    }
                } else if !tool_args.contains_key(item) {
                    unknown.push(format!("{head}.{item}"));
                }
            }
        }

        // 2. Standalone key=val assignment (excluding ==, <=, >=, !=)
        if !handled
            && !trimmed.contains("==")
            && !trimmed.contains("<=")
            && !trimmed.contains(">=")
            && !trimmed.contains("!=")
            && let Some((k, v)) = trimmed.split_once('=')
        {
            let key = k.trim();
            let val = v.trim();
            if is_lower_wire_token(key) {
                handled = true;
                if !wire_ids.contains(key) {
                    unknown.push(key.to_string());
                } else if let Some(constraint) = merged.get(key)
                    && !validate_arg_value(constraint, val)
                {
                    unknown.push(format!("{key}={val}"));
                }
            }
        }

        // 3. Comparison expressions: lhs (==|<=|>=|!=) rhs
        if !handled
            && let Some((l, r)) = ["==", "<=", ">=", "!="]
                .into_iter()
                .find_map(|op| trimmed.split_once(op))
        {
            let lhs = l.trim().strip_suffix("[]").unwrap_or(l.trim());
            let rhs_raw = r.trim();
            let rhs_unquoted = rhs_raw
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(rhs_raw);
            let rhs = rhs_unquoted.strip_suffix("[]").unwrap_or(rhs_unquoted);
            if is_lower_wire_token(lhs) || is_lower_wire_token(rhs) {
                handled = true;
                if is_lower_wire_token(lhs)
                    && !is_non_wire_allowlisted_token(lhs)
                    && !wire_ids.contains(lhs)
                {
                    unknown.push(lhs.to_string());
                }
                if is_lower_wire_token(rhs)
                    && !is_non_wire_allowlisted_token(rhs)
                    && !wire_ids.contains(rhs)
                {
                    unknown.push(rhs.to_string());
                }
            }
        }

        // 4. Dotted lowercase wire paths: e.g. untrusted_text.headlines, top_moves[].unit
        if !handled && trimmed.contains('.') {
            let segs: Vec<&str> = trimmed
                .split('.')
                .map(|s| s.strip_suffix("[]").unwrap_or(s))
                .collect();
            if segs.len() >= 2 && segs.iter().all(|s| is_lower_wire_token(s)) {
                handled = true;
                for seg in segs {
                    if !wire_ids.contains(seg) {
                        unknown.push(seg.to_string());
                    }
                }
            }
        }

        // 5. Single-word or snake_case lowercase token (optionally quoted or trailing `[]`)
        if !handled {
            let unquoted = trimmed
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(trimmed);
            let bare = unquoted.strip_suffix("[]").unwrap_or(unquoted);
            if (is_snake_case_identifier(bare) || is_lower_wire_token(bare))
                && !is_non_wire_allowlisted_token(bare)
                && !wire_ids.contains(bare)
            {
                unknown.push(bare.to_string());
            }
        }

        let _ = parts.next();
    }
    unknown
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

    let wire_ids = build_mcp_wire_identifier_set();

    // Check every backticked snake_case identifier across skills and root rules
    // resolves strictly to an MCP wire schema field, CompactTable column, tool inputSchema,
    // or serialized enum/wire literal.
    for rel in audited_docs {
        let raw = std::fs::read_to_string(root().join(rel))
            .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));
        let unknown = unknown_doc_identifiers(&raw, &wire_ids);
        assert!(
            unknown.is_empty(),
            "{rel} references unknown/stale identifier(s) {unknown:?} not found in MCP wire schemas, CompactTable columns, tool inputSchemas, or serialized enums"
        );
    }
}

#[test]
fn wire_identifier_validator_rejects_cli_only_and_phantom_fields() {
    let wire_ids = build_mcp_wire_identifier_set();
    for bad in [
        "suppressed_metrics",
        "data_status",
        "heavy_selling",
        "data_completeness",
        "mandatory_disclosures",
        "truncated",
        "truncated_fields",
        "ar_vs_rev_pp",
        "inv_vs_rev_pp",
        "level_band",
        "value",
        "series",
        "lookback",
        "score",
        "\"bogus\"",
        "get_dossier(ticker, section=\"bogus\")",
        "since=\"90d\"",
        "diff=\"90d\"",
        "watch=\"yes\"",
        "get_dossier(ticker, window=\"30d\")",
        "get_macro_regime(section=\"unknown\")",
        "fred_series.level_band",
        "bogus_metric <= 0",
        "Conviction <= bogus_cap",
        "phantom_ratio >= 1.5",
        "crowd_state != bogus_state",
        "bogus_field != 0",
        "bogus_arr[]",
    ] {
        let sample = format!("Check `{bad}` before concluding.");
        let unknown = unknown_doc_identifiers(&sample, &wire_ids);
        assert!(
            !unknown.is_empty(),
            "validator must reject CLI-only/phantom token `{bad}`"
        );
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
        "active_warnings",
        "falsification_anchors",
        "allowed_verdicts",
        "confidence_cap",
    ];
    let banned_prose_clamps = [
        "two hundred eighty",
        "three hundred to four hundred fifty",
        "under twenty-five",
        "under twenty",
        "zero repeated table decimals",
        "without repeating any decimal",
        "obey per-section length caps",
        "mandatory_disclosures",
        "truncated_fields",
        "suppressed_metrics",
        "data_status",
        "data_completeness",
        "ar_vs_rev_pp",
        "inv_vs_rev_pp",
        "recommended_verdict",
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
                "{rel} contains banned prose clamp or phantom identifier `{clamp}`"
            );
        }
    }

    let rules = std::fs::read_to_string(root().join("rules/AGENTS.md"))
        .expect("rules/AGENTS.md must exist");
    for req in ["\"no data\"", "\"no red flags\"", "not_applicable"] {
        assert!(
            rules.contains(req),
            "rules/AGENTS.md missing required hygiene invariant `{req}`"
        );
    }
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
    assert!(
        !rules.contains("\r\n"),
        "rules/AGENTS.md contains CRLF line endings; enforce LF via .gitattributes"
    );
    let rules_lf = rules.replace("\r\n", "\n");
    assert!(
        rules_lf.len() <= 1_300,
        "rules/AGENTS.md is {} LF bytes, exceeds 1,300 byte ceiling",
        rules_lf.len()
    );
    let rules_crlf_len = rules_lf.replace('\n', "\r\n").len();
    assert!(
        rules_crlf_len <= 1_300,
        "rules/AGENTS.md would be {rules_crlf_len} CRLF bytes, exceeds 1,300 byte ceiling"
    );

    let equity_skill = std::fs::read_to_string(root().join("skills/expectations-audit/SKILL.md"))
        .expect("skills/expectations-audit/SKILL.md must exist");
    for term in [
        "FINRA daily short volume (not short interest)",
        "analyst buy rating",
        "quant_prior_verdict",
        "downgrade_triggers",
        "edgar_url_base",
        "\"no data\"",
        "\"no red flags\"",
        "not_applicable",
        "CompactTable",
        "Zero mental math",
        "non-advisory disclaimer",
    ] {
        assert!(
            equity_skill.contains(term),
            "skills/expectations-audit/SKILL.md missing required invariant `{term}`"
        );
    }
    assert!(
        !equity_skill.contains("\r\n"),
        "skills/expectations-audit/SKILL.md contains CRLF line endings; enforce LF via .gitattributes"
    );
    let equity_lf = equity_skill.replace("\r\n", "\n");
    assert!(
        equity_lf.len() <= 5_800,
        "skills/expectations-audit/SKILL.md is {} LF bytes, exceeds 5,800 byte ceiling",
        equity_lf.len()
    );
    let equity_crlf_len = equity_lf.replace('\n', "\r\n").len();
    assert!(
        equity_crlf_len <= 5_800,
        "skills/expectations-audit/SKILL.md would be {equity_crlf_len} CRLF bytes, exceeds 5,800 byte ceiling"
    );

    let macro_skill = std::fs::read_to_string(root().join("skills/macro-regime/SKILL.md"))
        .expect("skills/macro-regime/SKILL.md must exist");
    for term in [
        "quant_prior_regime",
        "`band`",
        "\"no data\"",
        "\"no red flags\"",
        "not_applicable",
        "CompactTable",
        "Zero mental math",
        "non-advisory disclaimer",
    ] {
        assert!(
            macro_skill.contains(term),
            "skills/macro-regime/SKILL.md missing required guard `{term}`"
        );
    }
    assert!(
        !macro_skill.contains("\r\n"),
        "skills/macro-regime/SKILL.md contains CRLF line endings; enforce LF via .gitattributes"
    );
    let macro_lf = macro_skill.replace("\r\n", "\n");
    assert!(
        macro_lf.len() <= 4_400,
        "skills/macro-regime/SKILL.md is {} LF bytes, exceeds 4,400 byte ceiling",
        macro_lf.len()
    );
    let macro_crlf_len = macro_lf.replace('\n', "\r\n").len();
    assert!(
        macro_crlf_len <= 4_400,
        "skills/macro-regime/SKILL.md would be {macro_crlf_len} CRLF bytes, exceeds 4,400 byte ceiling"
    );
}
