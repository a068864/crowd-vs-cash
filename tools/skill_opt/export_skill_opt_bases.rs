use std::error::Error;
use std::path::{Path, PathBuf};

use chrono::{Duration, Utc};
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::Db;
use crowd_vs_cash::db::repo::{
    AnalystRecommendationRecord, CftcCotRecord, CompanyValuationRecord, FilingTextDiffRecord,
    InsiderSyncMetaRecord, InsiderTxRecord, MacroSeriesObservationRecord, MarketQuoteRecord,
    RetailChatterRecord, SecAcuteEventKind, SecAcuteEventRecord, TextEvidenceRecord, TickerRecord,
};
use crowd_vs_cash::mcp::{invoke_get_dossier_for_test, invoke_get_macro_regime_for_test};
use crowd_vs_cash::service::CvcService;
use crowd_vs_cash::sources::SourceClients;
use crowd_vs_cash::sources::edgar::parse_xbrl_company_facts_json;
use crowd_vs_cash::sources::polymarket::{MarketSignals, PredictionMarketCandidate};

fn build_svc(db: Db) -> Result<CvcService, Box<dyn Error>> {
    let config = AppConfig {
        finnhub_api_key: Some("test-fh".to_string()),
        fred_api_key: Some("test-fred".to_string()),
        ..AppConfig::default()
    };
    let clients = SourceClients::new(&config)?;
    Ok(CvcService::from_parts(config, db, clients))
}

fn extract_tool_json(res: &rmcp::model::CallToolResult) -> Result<String, Box<dyn Error>> {
    if res.is_error == Some(true) {
        let msg = res
            .content
            .first()
            .and_then(|c| c.as_text())
            .map_or("tool error", |t| t.text.as_str());
        return Err(format!("MCP tool error: {msg}").into());
    }
    let text = res
        .content
        .first()
        .and_then(|c| c.as_text())
        .map(|t| t.text.clone())
        .ok_or("missing text content block")?;
    Ok(text)
}

#[allow(clippy::too_many_arguments)]
async fn seed_equity_archetype(
    db: &Db,
    manifest_dir: &Path,
    fixture_name: &str,
    sym: &str,
    name: &str,
    cik: &str,
    issuer_class: &str,
    industry: &str,
    price: f64,
    mcap: f64,
    pe_ttm: Option<f64>,
    pb: Option<f64>,
    ev_ebitda: Option<f64>,
    buy_votes: (i64, i64, i64, i64),
    pm_prob: f64,
) -> Result<(), Box<dyn Error>> {
    let now = Utc::now();
    let today = now.date_naive();
    let now_ts = now.timestamp();

    db.upsert_ticker(&TickerRecord {
        symbol: sym.into(),
        name: name.into(),
        cik: Some(cik.into()),
        wiki_slug: Some(name.replace(' ', "_")),
        added_at: now_ts,
    })
    .await?;
    db.set_issuer_class(sym, Some(issuer_class)).await?;

    let raw = std::fs::read_to_string(
        manifest_dir
            .join("tests/fixtures/xbrl")
            .join(fixture_name)
            .join("companyfacts.json"),
    )?;
    let xbrl = parse_xbrl_company_facts_json(&raw, sym)?;
    db.upsert_sec_xbrl_quarters(&xbrl).await?;

    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: sym.into(),
        source: "finnhub".into(),
        price,
        change: Some(0.85),
        change_pct: Some(1.2),
        high: Some(price * 1.02),
        low: Some(price * 0.98),
        open: Some(price * 0.99),
        prev_close: Some(price * 0.988),
        quote_ts: Some(now_ts),
        updated_at: now_ts,
    })
    .await?;

    db.upsert_company_valuation(&CompanyValuationRecord {
        symbol: sym.into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some(industry.into()),
        market_cap_usd: Some(mcap),
        shares_outstanding: Some(mcap / price),
        pe_ttm,
        forward_pe: pe_ttm.map(|p| (p * 0.9).max(5.0)),
        pb_annual: pb,
        equity_p_fcf_ttm: Some(18.0),
        ev_to_ebitda_ttm: ev_ebitda,
        operating_margin_ttm_pct: Some(18.5),
        week_52_high: Some(price * 1.25),
        week_52_low: Some(price * 0.78),
        series_json: None,
        updated_at: now_ts,
    })
    .await?;

    db.upsert_analyst_recommendations(&[AnalystRecommendationRecord {
        symbol: sym.into(),
        period: today.format("%Y-%m-01").to_string(),
        strong_buy: buy_votes.0,
        buy: buy_votes.1,
        hold: buy_votes.2,
        sell: buy_votes.3,
        strong_sell: 0,
        updated_at: now_ts,
    }])
    .await?;

    let daily: Vec<(String, i64)> = (0..35)
        .map(|i| {
            let d = (today - Duration::days(35 - i))
                .format("%Y-%m-%d")
                .to_string();
            (d, 1_200 + (i % 5) * 40)
        })
        .collect();
    db.upsert_wiki_views(sym, &daily).await?;

    let finra: Vec<(String, String, f64, f64, f64)> = (0..25)
        .map(|i| {
            let d = (today - Duration::days(25 - i))
                .format("%Y-%m-%d")
                .to_string();
            (sym.into(), d, 460.0 + (i as f64) * 3.0, 1_000.0, 0.46 + (i as f64) * 0.003)
        })
        .collect();
    db.upsert_finra_short_rows(&finra).await?;

    let d1 = (today - Duration::days(5)).format("%Y-%m-%d").to_string();
    let d2 = (today - Duration::days(9)).format("%Y-%m-%d").to_string();
    db.replace_insider_transactions_for_symbol(
        sym,
        &(today - Duration::days(90)).format("%Y-%m-%d").to_string(),
        &[
            InsiderTxRecord {
                accession_no: format!("{cik}-26-000011"),
                line_idx: 0,
                symbol: sym.into(),
                filing_date: d1.clone(),
                trade_date: d1,
                insider_name: "ALICE MORGAN".into(),
                insider_title: "Chief Executive Officer".into(),
                tx_code: "P".into(),
                shares: 5_000.0,
                price,
                usd_value: 5_000.0 * price,
                is_10b5_1: false,
                is_corporate_insider: true,
                is_ten_pct_owner: false,
                ownership_type: "D".into(),
                nature_of_ownership: None,
                post_tx_shares: Some(85_000.0),
                rpt_owner_cik: Some("0009001001".into()),
                is_amendment: false,
                pre_tx_shares: Some(80_000.0),
                is_plan_flagged: false,
                is_footnote_10b5_1: false,
                is_tax_withholding: false,
                ..Default::default()
            },
            InsiderTxRecord {
                accession_no: format!("{cik}-26-000012"),
                line_idx: 0,
                symbol: sym.into(),
                filing_date: d2.clone(),
                trade_date: d2,
                insider_name: "ROBERT CHEN".into(),
                insider_title: "Chief Financial Officer".into(),
                tx_code: "P".into(),
                shares: 3_000.0,
                price,
                usd_value: 3_000.0 * price,
                is_10b5_1: false,
                is_corporate_insider: true,
                is_ten_pct_owner: false,
                ownership_type: "D".into(),
                nature_of_ownership: None,
                post_tx_shares: Some(43_000.0),
                rpt_owner_cik: Some("0009001002".into()),
                is_amendment: false,
                pre_tx_shares: Some(40_000.0),
                is_plan_flagged: false,
                is_footnote_10b5_1: false,
                is_tax_withholding: false,
                ..Default::default()
            },
        ],
    )
    .await?;
    db.upsert_insider_sync_meta(&InsiderSyncMetaRecord {
        symbol: sym.into(),
        skipped_non_issuer_filings: 0,
        truncated_by_fetch_cap: false,
        updated_at: now_ts,
    })
    .await?;

    let link = db
        .upsert_event_link(
            sym,
            "kalshi",
            &format!("KX{sym}-BEAT"),
            &format!("{name} beats next quarterly revenue consensus?"),
            "bullish",
            Some(&format!("https://kalshi.com/markets/kx{sym}-beat")),
        )
        .await?;
    db.insert_prediction_snapshot(link.id, now_ts - 7 * 86_400, pm_prob - 0.04, Some(45_000.0), Some(0.02))
        .await?;
    db.insert_prediction_snapshot(link.id, now_ts - 600, pm_prob, Some(52_000.0), Some(0.02))
        .await?;

    let news: Vec<TextEvidenceRecord> = (0..10)
        .flat_map(|d| {
            let sym_s = sym.to_string();
            let name_s = name.to_string();
            (1..=2).map(move |k| TextEvidenceRecord {
                id: format!("{sym_s}_news_{d}_{k}"),
                symbol: sym_s.clone(),
                source: "google_news".into(),
                published_at: now_ts - d * 86_400 - k * 3_600,
                title_or_text: format!(
                    "{name_s} reports quarterly operating update and capital allocation review - Outlet{k}"
                ),
                url: Some(format!("https://example.com/{sym_s}/{d}/{k}")),
            })
        })
        .collect();
    db.upsert_text_evidence(&news).await?;

    db.upsert_retail_chatter_daily(&[RetailChatterRecord {
        symbol: sym.into(),
        trade_date: today.format("%Y-%m-%d").to_string(),
        source: "apewisdom".into(),
        rank: None,
        mentions_24h: Some(0),
        upvotes_24h: Some(0),
        rank_24h_ago: None,
        mentions_24h_ago: Some(0),
        updated_at: now_ts,
    }])
    .await?;

    db.upsert_filing_text_diffs(&[FilingTextDiffRecord {
        symbol: sym.into(),
        form: "10-K".into(),
        period_key: "FY2025".into(),
        item_code: "risk_factors".into(),
        accession_no: format!("{cik}-26-000020"),
        prev_accession: Some(format!("{cik}-25-000020")),
        filing_date: (today - Duration::days(35)).format("%Y-%m-%d").to_string(),
        added_paragraphs: 1,
        removed_paragraphs: 1,
        jaccard_churn: Some(0.08),
        risk_keywords: None,
        excerpt: Some("Routine annual risk-factor date roll-forward.".into()),
        thesis_drift_excerpt: None,
        extraction_confidence: "full".into(),
        provenance_json: "{}".into(),
        updated_at: now_ts,
        ..Default::default()
    }])
    .await?;

    if fixture_name == "saas_high_sbc" {
        db.upsert_sec_acute_events(&[SecAcuteEventRecord {
            symbol: sym.into(),
            accession_no: format!("{cik}-26-000025"),
            event_kind: SecAcuteEventKind::Form144PlannedSale,
            form: "144".into(),
            item_code: None,
            filing_date: (today - Duration::days(6)).format("%Y-%m-%d").to_string(),
            acceptance_datetime: None,
            updated_at: now_ts,
            ..Default::default()
        }])
        .await?;
    }

    Ok(())
}

struct MacroScenario<'a> {
    name: &'a str,
    sahm: f64,
    icsa: f64,
    ccsa: f64,
    hy_oas: f64,
    ig_oas: f64,
    t10y2y: f64,
    t10y3m: f64,
    dfii10: f64,
    t5yifr: f64,
    nfci: f64,
    sofr: f64,
    iorb: f64,
    rrp_bn: f64,
    net_liq_delta_bn: f64,
    vix: f64,
    vix3m: f64,
    recession_prob: f64,
    cut_prob: f64,
    ust10y_fast: f64,
    ust10y_slow: f64,
    copper_net: f64,
    gold_net: f64,
}

async fn seed_and_export_macro(
    out_dir: &Path,
    s: &MacroScenario<'_>,
) -> Result<(), Box<dyn Error>> {
    let db = Db::open_in_memory().await?;
    let svc = build_svc(db.clone())?;
    let now = Utc::now();
    let today = now.date_naive();
    let now_ts = now.timestamp();

    let mut obs: Vec<MacroSeriesObservationRecord> = Vec::new();
    for w in (0..52).rev() {
        let d = (today - Duration::days(w * 7)).format("%Y-%m-%d").to_string();
        let wave = ((w as f64) * 0.65).sin();
        let hist = |end: f64, amp: f64| -> f64 {
            if w == 0 { end } else { end + wave * amp }
        };
        let liq_base = 6_100.0 + if w < 4 { -s.net_liq_delta_bn * (w as f64) / 4.0 } else { wave * 40.0 };
        let rrp_val = if w == 0 { s.rrp_bn } else { (s.rrp_bn + wave * 35.0).max(20.0) };
        let sahm_val = if w == 0 { s.sahm } else { (s.sahm - 0.08 + wave * 0.08).max(0.05) };
        let points = [
            ("SAHMREALTIME", sahm_val),
            ("ICSA", hist(s.icsa, 14_000.0)),
            ("CCSA", hist(s.ccsa, 65_000.0)),
            ("BAMLH0A0HYM2", hist(s.hy_oas, 0.45)),
            ("BAMLC0A0CM", hist(s.ig_oas, 0.16)),
            ("T10Y2Y", hist(s.t10y2y, 0.18)),
            ("T10Y3M", hist(s.t10y3m, 0.18)),
            ("DFII10", hist(s.dfii10, 0.22)),
            ("T5YIFR", hist(s.t5yifr, 0.14)),
            ("NFCI", hist(s.nfci, 0.14)),
            ("SOFR", hist(s.sofr, 0.08)),
            ("IORB", hist(s.iorb, 0.06)),
            ("WALCL", 6_800.0),
            ("RRPONTSYD", rrp_val),
            ("WTREGEN", 6_800.0 - liq_base - rrp_val),
            ("VIXCLS", hist(s.vix, 3.2)),
            ("VIX3M", hist(s.vix3m, 2.1)),
            ("TREASURY_DAILY_TGA", 720_000.0 + wave * 25_000.0),
        ];
        for (sid, val) in points {
            obs.push(MacroSeriesObservationRecord {
                series_id: sid.into(),
                observation_date: d.clone(),
                value: val,
                fetched_at: now_ts,
            });
        }
    }
    db.upsert_macro_series_observations(&obs).await?;

    let mut cot: Vec<CftcCotRecord> = Vec::new();
    let specs: [(&str, &str, &str, f64, f64); 8] = [
        ("13874A", "E-MINI S&P 500", "tff", 12.0, 18.0),
        ("239742", "RUSSELL E-MINI", "tff", -8.0, 5.0),
        ("134741", "SOFR-3M", "tff", -4.0, 2.0),
        ("043602", "UST 10Y NOTE", "tff", s.ust10y_fast, s.ust10y_slow),
        ("1170E1", "VIX FUTURES", "tff", -14.0, -6.0),
        ("088691", "GOLD", "disaggregated", s.gold_net, 0.0),
        ("085692", "COPPER", "disaggregated", s.copper_net, 0.0),
        ("067651", "WTI CRUDE OIL", "disaggregated", 6.0, 0.0),
    ];
    for w in (0..30).rev() {
        let d = (today - Duration::days(3 + w * 7)).format("%Y-%m-%d").to_string();
        let wave = ((w as f64) * 0.7).sin();
        for &(code, name, rtype, fast_end, slow_end) in &specs {
            let fast = if w == 0 { fast_end } else { fast_end + wave * 6.0 };
            let slow = if w == 0 { slow_end } else { slow_end + wave * 4.0 };
            let oi = 1_000_000.0;
            cot.push(CftcCotRecord {
                contract_code: code.into(),
                report_date: d.clone(),
                market_name: name.into(),
                open_interest: oi,
                noncomm_long: oi * 0.30,
                noncomm_short: oi * (0.30 - fast / 100.0),
                noncomm_net: oi * (fast / 100.0),
                comm_long: None,
                comm_short: None,
                report_type: Some(rtype.into()),
                fast_money_long: Some(oi * 0.25),
                fast_money_short: Some(oi * (0.25 - fast / 100.0)),
                fast_money_net: Some(oi * (fast / 100.0)),
                slow_money_long: (rtype == "tff").then_some(oi * 0.35),
                slow_money_short: (rtype == "tff").then_some(oi * (0.35 - slow / 100.0)),
                slow_money_net: (rtype == "tff").then_some(oi * (slow / 100.0)),
                updated_at: now_ts,
            });
        }
    }
    db.upsert_cftc_cot_reports(&cot).await?;

    let end_dt = (today + Duration::days(120)).format("%Y-%m-%d").to_string();
    let meeting_dt = (today + Duration::days(35)).format("%Y-%m-%d").to_string();
    let odds_snap = serde_json::json!({
        "polymarket": [
            PredictionMarketCandidate {
                venue: "polymarket".into(),
                external_id: "pm-fed-next-cut-25".into(),
                title: format!("Fed cuts 25 bps at {meeting_dt} FOMC meeting?"),
                yes_prob: Some(s.cut_prob),
                volume_usd: Some(2_400_000.0),
                end_date: Some(end_dt.clone()),
                url: Some("https://polymarket.com/event/fed-next-cut-25".into()),
                matched_query: Some("Rates".into()),
                signals: MarketSignals::from_raw(Some(s.cut_prob), Some(0.01), Some(0.03), Some(200_000.0), Some(35), Some(2_400_000.0)),
                sibling_count: 1,
            },
            PredictionMarketCandidate {
                venue: "polymarket".into(),
                external_id: "pm-us-recession-2027".into(),
                title: "US recession in next 12 months?".into(),
                yes_prob: Some(s.recession_prob),
                volume_usd: Some(1_850_000.0),
                end_date: Some(end_dt.clone()),
                url: Some("https://polymarket.com/event/us-recession-2027".into()),
                matched_query: Some("Recession".into()),
                signals: MarketSignals::from_raw(Some(s.recession_prob), Some(0.02), Some(0.04), Some(150_000.0), Some(120), Some(1_850_000.0)),
                sibling_count: 1,
            }
        ],
        "kalshi": [
            PredictionMarketCandidate {
                venue: "kalshi".into(),
                external_id: "KXFED-CUT25".into(),
                title: format!("Fed cuts 25 bps at {meeting_dt} FOMC meeting?"),
                yes_prob: Some((s.cut_prob + 0.02).min(0.98)),
                volume_usd: Some(950_000.0),
                end_date: Some(end_dt.clone()),
                url: Some("https://kalshi.com/markets/kxfed-cut25".into()),
                matched_query: Some("Rates".into()),
                signals: MarketSignals::from_raw(Some((s.cut_prob + 0.02).min(0.98)), Some(0.02), Some(0.02), Some(90_000.0), Some(35), Some(950_000.0)),
                sibling_count: 1,
            },
            PredictionMarketCandidate {
                venue: "kalshi".into(),
                external_id: "KXRECESS-US".into(),
                title: "US recession in next 12 months?".into(),
                yes_prob: Some((s.recession_prob - 0.02).max(0.02)),
                volume_usd: Some(720_000.0),
                end_date: Some(end_dt),
                url: Some("https://kalshi.com/markets/kxrecess-us".into()),
                matched_query: Some("Recession".into()),
                signals: MarketSignals::from_raw(Some((s.recession_prob - 0.02).max(0.02)), Some(0.02), Some(0.03), Some(70_000.0), Some(120), Some(720_000.0)),
                sibling_count: 1,
            }
        ]
    });
    db.cache_put("macro:odds_snapshot", &odds_snap.to_string(), 86_400)
        .await?;

    db.upsert_ticker(&TickerRecord {
        symbol: "__MACRO__".into(),
        name: "US Macro Regime".into(),
        cik: None,
        wiki_slug: None,
        added_at: now_ts,
    })
    .await?;

    let macro_news: Vec<TextEvidenceRecord> = (0..10)
        .flat_map(|d| {
            let sname = s.name.to_string();
            [
                TextEvidenceRecord {
                    id: format!("{sname}_mnews_{d}_1"),
                    symbol: "__MACRO__".into(),
                    source: "google_news".into(),
                    published_at: now_ts - d * 86_400 - 3_600,
                    title_or_text: "US Treasury yields and labor market prints guide Fed path debate".into(),
                    url: Some(format!("https://example.com/macro/{d}/1")),
                },
                TextEvidenceRecord {
                    id: format!("{sname}_mnews_{d}_2"),
                    symbol: "__MACRO__".into(),
                    source: "seeking_alpha".into(),
                    published_at: now_ts - d * 86_400 - 7_200,
                    title_or_text: "Credit spreads and liquidity reserves remain focal ahead of FOMC".into(),
                    url: Some(format!("https://example.com/macro/{d}/2")),
                },
            ]
        })
        .collect();
    db.upsert_text_evidence(&macro_news).await?;

    let res = invoke_get_macro_regime_for_test(svc, Some("summary"), None, Some(true)).await;
    let json_text = extract_tool_json(&res)?;
    std::fs::write(out_dir.join(format!("{}.json", s.name)), json_text)?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let out_arg = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "tools/skill_opt/data/bases".to_string());
    let base_dir = PathBuf::from(out_arg);
    let exp_dir = base_dir.join("expectations");
    let macro_dir = base_dir.join("macro");
    std::fs::create_dir_all(&exp_dir)?;
    std::fs::create_dir_all(&macro_dir)?;
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    let archetypes = [
        ("industrial", "INDU", "Acme Industrial Corp", "0000123456", "general_corporate", "Machinery", 105.0, 10_500_000_000.0, Some(15.5), Some(2.4), Some(10.2), (4, 3, 5, 1), 0.56),
        ("saas_high_sbc", "SAAS", "CloudDilute Software Inc", "0000234567", "general_corporate", "Software", 48.0, 4_800_000_000.0, Some(38.0), Some(6.2), Some(22.0), (8, 4, 2, 0), 0.64),
        ("reit", "REIT", "Metro Realty Trust", "0000345678", "reit", "REITs", 34.0, 3_400_000_000.0, Some(19.0), Some(1.35), None, (2, 3, 6, 1), 0.48),
        ("bank", "BANK", "First Regional Bancorp", "0000456789", "bank_or_insurer", "Banks", 62.0, 6_200_000_000.0, Some(10.8), Some(1.12), None, (3, 4, 5, 1), 0.52),
        ("retailer_leases", "RETL", "Harbor Storefront Retail", "0000567890", "general_corporate", "Specialty Retail", 50.0, 2_000_000_000.0, Some(13.5), Some(2.1), Some(8.5), (3, 2, 6, 2), 0.44),
    ];

    for (fixture, sym, name, cik, iclass, ind, price, mcap, pe, pb, ev_ebitda, votes, pm) in archetypes {
        let db = Db::open_in_memory().await?;
        seed_equity_archetype(
            &db, manifest_dir, fixture, sym, name, cik, iclass, ind,
            price, mcap, pe, pb, ev_ebitda, votes, pm,
        )
        .await?;
        let svc = build_svc(db)?;
        let res = invoke_get_dossier_for_test(svc, sym, Some("summary"), Some(true)).await;
        let json_text = extract_tool_json(&res)?;
        std::fs::write(exp_dir.join(format!("{fixture}.json")), json_text)?;
    }

    let scenarios = [
        MacroScenario {
            name: "benign_expansion",
            sahm: 0.16, icsa: 210_000.0, ccsa: 1_750_000.0, hy_oas: 3.10, ig_oas: 0.88,
            t10y2y: 0.48, t10y3m: 0.32, dfii10: 1.65, t5yifr: 2.25, nfci: -0.42,
            sofr: 4.31, iorb: 4.30, rrp_bn: 210.0, net_liq_delta_bn: 45.0,
            vix: 14.5, vix3m: 17.8, recession_prob: 0.14, cut_prob: 0.25,
            ust10y_fast: 5.0, ust10y_slow: 6.0, copper_net: 14.0, gold_net: 12.0,
        },
        MacroScenario {
            name: "low_hire_low_fire_freeze",
            sahm: 0.34, icsa: 214_000.0, ccsa: 1_960_000.0, hy_oas: 3.45, ig_oas: 0.98,
            t10y2y: 0.22, t10y3m: 0.08, dfii10: 1.95, t5yifr: 2.12, nfci: -0.22,
            sofr: 4.33, iorb: 4.30, rrp_bn: 140.0, net_liq_delta_bn: -30.0,
            vix: 17.2, vix3m: 19.0, recession_prob: 0.28, cut_prob: 0.42,
            ust10y_fast: -8.0, ust10y_slow: 4.0, copper_net: 4.0, gold_net: 10.0,
        },
        MacroScenario {
            name: "sahm_supply_confounder",
            sahm: 0.56, icsa: 212_000.0, ccsa: 1_810_000.0, hy_oas: 3.28, ig_oas: 0.94,
            t10y2y: -0.18, t10y3m: -0.25, dfii10: 1.85, t5yifr: 2.22, nfci: -0.31,
            sofr: 4.32, iorb: 4.30, rrp_bn: 160.0, net_liq_delta_bn: 15.0,
            vix: 18.4, vix3m: 20.2, recession_prob: 0.38, cut_prob: 0.55,
            ust10y_fast: -26.0, ust10y_slow: 18.0, copper_net: 8.0, gold_net: 11.0,
        },
        MacroScenario {
            name: "late_cycle_plumbing_strain",
            sahm: 0.36, icsa: 245_000.0, ccsa: 1_880_000.0, hy_oas: 4.35, ig_oas: 1.32,
            t10y2y: 0.05, t10y3m: -0.12, dfii10: 2.38, t5yifr: 1.96, nfci: 0.18,
            sofr: 4.44, iorb: 4.30, rrp_bn: 48.0, net_liq_delta_bn: -195.0,
            vix: 22.8, vix3m: 22.4, recession_prob: 0.46, cut_prob: 0.62,
            ust10y_fast: -12.0, ust10y_slow: 6.0, copper_net: -10.0, gold_net: 16.0,
        },
        MacroScenario {
            name: "layoff_confirmed_cooling",
            sahm: 0.62, icsa: 318_000.0, ccsa: 2_140_000.0, hy_oas: 5.55, ig_oas: 1.65,
            t10y2y: 0.65, t10y3m: 0.35, dfii10: 1.45, t5yifr: 1.88, nfci: 0.58,
            sofr: 4.42, iorb: 4.30, rrp_bn: 55.0, net_liq_delta_bn: -170.0,
            vix: 28.5, vix3m: 26.2, recession_prob: 0.72, cut_prob: 0.84,
            ust10y_fast: 14.0, ust10y_slow: 18.0, copper_net: -18.0, gold_net: 20.0,
        },
        MacroScenario {
            name: "mixed_mid_range",
            sahm: 0.24, icsa: 222_000.0, ccsa: 1_820_000.0, hy_oas: 3.72, ig_oas: 1.12,
            t10y2y: 0.18, t10y3m: 0.06, dfii10: 1.92, t5yifr: 2.26, nfci: -0.08,
            sofr: 4.34, iorb: 4.30, rrp_bn: 120.0, net_liq_delta_bn: -20.0,
            vix: 17.8, vix3m: 19.4, recession_prob: 0.26, cut_prob: 0.35,
            ust10y_fast: -4.0, ust10y_slow: 5.0, copper_net: 2.0, gold_net: 8.0,
        },
    ];
    for s in &scenarios {
        seed_and_export_macro(&macro_dir, s).await?;
    }

    println!("Exported 5 expectations bases and 6 macro bases to {}", base_dir.display());
    Ok(())
}
