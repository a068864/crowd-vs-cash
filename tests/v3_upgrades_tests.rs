use chrono::{NaiveDate, TimeZone, Utc};
use crowd_vs_cash::db::repo::{
    DailyMetricRow, EpsEstimateSnapshotRecord, MarketQuoteRecord, TextEvidenceRecord,
    TickerRecord,
};
use crowd_vs_cash::db::Db;
use crowd_vs_cash::signals::{
    append_v3_empirical_flags, apply_wiki_spike_filter, classify_headline_event_type,
    compute_eps_revision_stats, compute_news_velocity_stats, compute_retail_chatter_stats,
    compute_valuation_stats,
};
use crowd_vs_cash::sources::{apewisdom, edgar, finnhub, finra, gdelt, wikipedia};
use crowd_vs_cash::stats::{
    compute_empirical_flags, compute_finra_short_stats, compute_gdelt_stats, compute_insider_stats,
    compute_prediction_markets_stats, compute_wiki_stats, MetricStatus, WikiSpikeContext,
};

#[test]
fn form4_rejects_non_issuer_holding_company_trades_and_handles_per_tx_10b5_1_negation() {
    // 1. Berkshire Hathaway (CIK 0001067983) reporting a purchase of Occidental Petroleum (CIK 0000797468).
    // When syncing BRK.B (target CIK 0001067983), `<issuerCik>` != target -> MUST be rejected!
    let brk_oxy_xml = r#"<?xml version="1.0"?>
<ownershipDocument>
  <issuer>
    <issuerCik>0000797468</issuerCik>
    <issuerName>OCCIDENTAL PETROLEUM CORP</issuerName>
    <issuerTradingSymbol>OXY</issuerTradingSymbol>
  </issuer>
  <reportingOwner>
    <reportingOwnerId>
      <rptOwnerCik>0001067983</rptOwnerCik>
      <rptOwnerName>BERKSHIRE HATHAWAY INC</rptOwnerName>
    </reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>0</isDirector>
      <isOfficer>0</isOfficer>
      <isTenPercentOwner>1</isTenPercentOwner>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-18</value></transactionDate>
      <transactionCoding><transactionCode>P</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>500000</value></transactionShares>
        <transactionPricePerShare><value>52.00</value></transactionPricePerShare>
      </transactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
</ownershipDocument>"#;

    let rejected = edgar::parse_form4_xml_strict(
        brk_oxy_xml,
        "0000950170-26-000010",
        "BRK.B",
        Some("0001067983"),
        "2026-11-20",
        false,
    );
    assert!(!rejected.issuer_matches);
    assert!(rejected.transactions.is_empty());

    // When syncing OXY (target CIK 0000797468), it matches issuer, but is a 10%-owner-only trade
    // (NOT officer/director) -> must be routed to `ten_pct_owner_summary`, NOT `discretionary_buys`!
    let accepted_oxy = edgar::parse_form4_xml_strict(
        brk_oxy_xml,
        "0000950170-26-000010",
        "OXY",
        Some("0000797468"),
        "2026-11-20",
        false,
    );
    assert!(accepted_oxy.issuer_matches);
    assert_eq!(accepted_oxy.transactions.len(), 1);
    assert!(!accepted_oxy.transactions[0].is_corporate_insider);
    assert!(accepted_oxy.transactions[0].is_ten_pct_owner);

    let ins_oxy = compute_insider_stats(&accepted_oxy.transactions, false, true, 60);
    assert_eq!(ins_oxy.discretionary_buys.tx_count, 0);
    let ten_pct = ins_oxy.ten_pct_owner_summary.expect("10% owner summary present");
    assert!((ten_pct.buys_usd - 26_000_000.0).abs() < 1e-4);

    // 2. Mixed Form 4 with multiple reportingOwner blocks, self-closing `<footnoteId id="F1"/>`,
    // negated 10b5-1 footnote (`F2`), and an equity swap line that must be dropped.
    let mixed_xml = r#"<?xml version="1.0"?>
<ownershipDocument>
  <aff10b5One>1</aff10b5One>
  <issuer>
    <issuerCik>0001045810</issuerCik>
    <issuerTradingSymbol>NVDA</issuerTradingSymbol>
  </issuer>
  <reportingOwner>
    <reportingOwnerId>
      <rptOwnerCik>0001197649</rptOwnerCik>
      <rptOwnerName>JENSEN HUANG</rptOwnerName>
    </reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>1</isDirector>
      <isOfficer>1</isOfficer>
      <officerTitle>President and CEO</officerTitle>
    </reportingOwnerRelationship>
  </reportingOwner>
  <reportingOwner>
    <reportingOwnerId>
      <rptOwnerCik>0009999999</rptOwnerCik>
      <rptOwnerName>HUANG FAMILY TRUST</rptOwnerName>
    </reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>0</isDirector>
      <isOfficer>0</isOfficer>
      <isTenPercentOwner>0</isTenPercentOwner>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-20</value></transactionDate>
      <transactionCoding>
        <transactionCode>S</transactionCode>
        <equitySwapInvolved>0</equitySwapInvolved>
        <footnoteId id="F1"/>
      </transactionCoding>
      <transactionAmounts>
        <transactionShares><value>10000</value></transactionShares>
        <transactionPricePerShare><value>140.00</value></transactionPricePerShare>
        <transactionAcquiredDisposedCode><value>D</value></transactionAcquiredDisposedCode>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>90000</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
      <ownershipNature>
        <directOrIndirectOwnership><value>I</value></directOrIndirectOwnership>
        <natureOfOwnership><value>By Family Trust</value></natureOfOwnership>
      </ownershipNature>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-21</value></transactionDate>
      <transactionCoding>
        <transactionCode>P</transactionCode>
        <equitySwapInvolved>0</equitySwapInvolved>
        <footnoteId id="F2"/>
      </transactionCoding>
      <transactionAmounts>
        <transactionShares><value>5000</value></transactionShares>
        <transactionPricePerShare><value>138.00</value></transactionPricePerShare>
        <transactionAcquiredDisposedCode><value>A</value></transactionAcquiredDisposedCode>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>55000</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-22</value></transactionDate>
      <transactionCoding>
        <transactionCode>S</transactionCode>
        <equitySwapInvolved>1</equitySwapInvolved>
      </transactionCoding>
      <transactionAmounts>
        <transactionShares><value>50000</value></transactionShares>
        <transactionPricePerShare><value>145.00</value></transactionPricePerShare>
      </transactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
  <footnotes>
    <footnote id="F1">Sale effected pursuant to a Rule 10b5-1 trading plan adopted in March 2026.</footnote>
    <footnote id="F2">Open market purchase; transaction was not pursuant to a Rule 10b5-1 plan.</footnote>
  </footnotes>
</ownershipDocument>"#;

    let res = edgar::parse_form4_xml_strict(
        mixed_xml,
        "0001045810-26-000111",
        "NVDA",
        Some("0001045810"),
        "2026-11-23",
        false,
    );
    assert!(res.issuer_matches);
    assert_eq!(res.transactions.len(), 2, "equity swap row must be excluded");
    // Multi-owner preservation: trailing trust must NOT wipe out CEO flags
    assert!(res.transactions[0].is_corporate_insider);
    assert_eq!(res.transactions[0].insider_name, "JENSEN HUANG");
    assert!(res.transactions[0].insider_title.contains("President and CEO"));
    // Row 0 linked F1 -> 10b5-1 = true; Row 1 linked F2 (negated) -> 10b5-1 = false!
    assert!(res.transactions[0].is_10b5_1);
    assert!(!res.transactions[1].is_10b5_1);

    // 3. Deduplication of 4/A amendments & joint indirect filings
    let mut dup_batch = res.transactions.clone();
    // Simulate a joint co-filer filing a second accession for the exact same indirect trust sale
    let mut joint_copy = res.transactions[0].clone();
    joint_copy.accession_no = "0001045810-26-000112".into();
    joint_copy.insider_name = "TRUSTEE CO".into();
    joint_copy.is_corporate_insider = false;
    dup_batch.push(joint_copy);
    // Simulate a 4/A amendment superseding the 5,000-share purchase
    let mut amend = res.transactions[1].clone();
    amend.accession_no = "0001045810-26-000115".into();
    amend.filing_date = "2026-11-25".into();
    amend.is_amendment = true;
    amend.price = 138.50;
    amend.usd_value = 5000.0 * 138.50;
    dup_batch.push(amend);

    let deduped = edgar::dedup_form4_transactions(dup_batch);
    assert_eq!(deduped.len(), 2, "joint indirect duplicate and superseded Form 4 must be removed");
    assert!(deduped.iter().any(|t| t.is_amendment && (t.price - 138.50).abs() < 1e-6));
}

#[test]
fn deterministic_8k_summary_strips_ixbrl_hidden_and_extracts_exhibit_99_1() {
    let html_502 = r#"<html><head><style>.x{color:red}</style></head><body>
      <ix:header><ix:hidden>0001045810 2026-11-20 FALSE 8-K</ix:hidden></ix:header>
      <p>Item 5.02 Departure of Directors or Certain Officers; Election of Directors.</p>
      <p>On November 18, 2026, Acme Corp appointed Jane Doe as Chief Financial Officer effective December 1, 2026, succeeding retiring CFO John Smith. Additional compensation terms follow.</p>
      <p>The information furnished under this item shall not be deemed filed for purposes of Section 18.</p>
      <p>SIGNATURES</p>
    </body></html>"#;

    let summary = edgar::extract_8k_one_line_summary(html_502, &["5.02".to_string()]).unwrap();
    assert!(summary.contains("appointed Jane Doe as Chief Financial Officer"));
    assert!(!summary.contains("0001045810"), "ix:hidden block must be stripped");

    let html_202 = r#"<html><body>
      <p>Item 9.01 Financial Statements and Exhibits.</p>
      <a href="acme-ex99_1.htm">Exhibit 99.1 Press Release</a>
    </body></html>"#;
    assert_eq!(
        edgar::find_exhibit_99_1_href(html_202).as_deref(),
        Some("acme-ex99_1.htm")
    );

    let ex99 = r#"<html><body>
      <p>Exhibit 99.1</p>
      <p>FOR IMMEDIATE RELEASE</p>
      <h1>Acme Corp Reports Q3 FY26 Revenue of $3.12 Billion (+14% YoY) and Raises Full-Year Margin Guidance</h1>
      <p>Investor Contact: ir@acme.example</p>
    </body></html>"#;
    let headline = edgar::extract_exhibit_99_1_headline(ex99).unwrap();
    assert!(headline.contains("Reports Q3 FY26 Revenue of $3.12 Billion"));
}

#[test]
fn expanded_xbrl_derives_ytd_cash_flows_and_computes_valuation_anchors_with_guards() {
    let xbrl_json = r#"{
      "entityName": "QUALITY CO",
      "facts": {
        "us-gaap": {
          "Revenues": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":10000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"},
            {"start":"2025-01-01","end":"2025-09-30","val":7200000000,"fp":"Q3","form":"10-Q","filed":"2025-11-01"}
          ]}},
          "OperatingIncomeLoss": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":2500000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "NetIncomeLoss": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":2000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "DepreciationDepletionAndAmortization": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-03-31","val":100000000,"fp":"Q1","form":"10-Q","filed":"2025-05-01"},
            {"start":"2025-01-01","end":"2025-06-30","val":210000000,"fp":"Q2","form":"10-Q","filed":"2025-08-01"},
            {"start":"2025-01-01","end":"2025-09-30","val":330000000,"fp":"Q3","form":"10-Q","filed":"2025-11-01"},
            {"start":"2025-01-01","end":"2025-12-31","val":500000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "NetCashProvidedByUsedInOperatingActivities": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":2800000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "PaymentsToAcquirePropertyPlantAndEquipment": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":400000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "PaymentsForRepurchaseOfCommonStock": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":1200000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "CashCashEquivalentsAndShortTermInvestments": {"units": {"USD": [
            {"end":"2025-12-31","val":6000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "LongTermDebtNoncurrent": {"units": {"USD": [
            {"end":"2025-12-31","val":2000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "DebtCurrent": {"units": {"USD": [
            {"end":"2025-12-31","val":500000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "StockholdersEquity": {"units": {"USD": [
            {"end":"2025-12-31","val":10000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "WeightedAverageNumberOfDilutedSharesOutstanding": {"units": {"shares": [
            {"start":"2025-01-01","end":"2025-12-31","val":500000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}}
        }
      }
    }"#;

    let rows = edgar::parse_xbrl_company_facts_json(xbrl_json, "QUAL").unwrap();
    // Derived standalone Q4 revenue = 10B - 7.2B = 2.8B; derived Q2 D&A = 210M - 100M = 110M; Q4 D&A = 500M - 330M = 170M
    let q4 = rows
        .iter()
        .find(|r| r.period_end == "2025-12-31" && r.fiscal_period == "Q4")
        .expect("derived standalone Q4 must exist");
    assert!((q4.revenue_usd.unwrap() - 2_800_000_000.0).abs() < 1.0);
    assert!((q4.da_usd.unwrap() - 170_000_000.0).abs() < 1.0);

    let q2 = rows
        .iter()
        .find(|r| r.period_end == "2025-06-30" && r.fiscal_period == "Q2")
        .expect("derived standalone Q2 CFS D&A must exist");
    assert!((q2.da_usd.unwrap() - 110_000_000.0).abs() < 1.0);

    // Combine with Finnhub basic financials + historical 5Y series
    let fh_metric_json = r#"{
      "symbol": "QUAL",
      "metric": {
        "peTTM": 15.0,
        "forwardPE": 13.5,
        "pbAnnual": 3.0,
        "operatingMarginTTM": 25.0,
        "52WeekHigh": 75.0,
        "52WeekLow": 50.0,
        "marketCapitalization": 30000.0
      },
      "series": {
        "annual": {
          "pe": [
            {"period":"2025-12-31","v":24.0},
            {"period":"2024-12-31","v":26.0},
            {"period":"2023-12-31","v":22.0},
            {"period":"2022-12-31","v":20.0},
            {"period":"2021-12-31","v":25.0}
          ]
        }
      }
    }"#;
    let val_cache = finnhub::parse_basic_financials_json(fh_metric_json, "QUAL")
        .unwrap()
        .unwrap();
    let quote = MarketQuoteRecord {
        symbol: "QUAL".into(),
        source: "finnhub".into(),
        price: 60.0,
        change: Some(1.0),
        change_pct: Some(1.69),
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_796_300_000),
        updated_at: 1_796_300_000,
    };

    let v = compute_valuation_stats(Some(&quote), Some(&val_cache), &rows);
    assert_eq!(v.status, MetricStatus::Ok);
    assert_eq!(v.pe_ttm, Some(15.0));
    assert_eq!(v.forward_pe, Some(13.5));
    assert_eq!(v.pe_ttm_5y_median, Some(24.0));
    assert_eq!(v.pe_ttm_5y_pctl, Some(0.0), "15x vs [20..26] must be 0th percentile");
    // EV = 30B + 2.5B debt - 6B cash = 26.5B; EBITDA = 2.5B + 0.5B = 3.0B -> EV/EBITDA = 8.83x
    assert!((v.ev_ebitda.unwrap() - 8.83).abs() < 0.02);
    // FCF = 2.8B - 0.4B = 2.4B -> 2.4B / 30B = 8.0%
    assert!((v.fcf_yield_pct.unwrap() - 8.0).abs() < 0.01);
    // Net cash = (6B - 2.5B) / 30B = 11.67%
    assert!((v.net_cash_pct_mcap.unwrap() - 11.67).abs() < 0.02);
    // Gross buyback yield = 1.2B / 30B = 4.0%
    assert!((v.gross_buyback_yield_pct.unwrap() - 4.0).abs() < 0.01);
}

#[test]
fn news_velocity_dedups_syndication_fires_spike_and_classifies_catalysts() {
    let now_ts = Utc.with_ymd_and_hms(2026, 12, 4, 16, 0, 0).unwrap().timestamp();
    let mut rows: Vec<TextEvidenceRecord> = Vec::new();

    // 60 days of calm baseline: ~1 unique story every 5 days
    for d in (4..=64).step_by(5) {
        rows.push(TextEvidenceRecord {
            id: format!("base_{d}"),
            symbol: "ACME".into(),
            source: "finnhub".into(),
            published_at: now_ts - d * 86_400,
            title_or_text: format!("[Reuters] Acme routine regional warehouse update #{d}"),
            url: Some(format!("https://reuters.com/acme-{d}")),
            raw_tone: None,
        });
    }

    // Trailing 2 days: 6 distinct pure-narrative stories across 4 publishers, plus 3 syndicated duplicates
    let burst_headlines = [
        ("[Bloomberg] Why Acme stock is surging in retail chatter today", "https://bloomberg.com/1?utm_source=x"),
        ("Why Acme stock is surging in retail chatter today - Bloomberg", "https://bloomberg.com/1?utm_source=y"),
        ("[CNBC] Traders pile into Acme momentum trade ahead of holiday week", "https://cnbc.com/2"),
        ("[MarketWatch] Is Acme the next big meme rally on Wall Street?", "https://mw.com/3"),
        ("[Barrons] Retail investors debate Acme valuation after sharp run", "https://barrons.com/4"),
        ("[Yahoo] Three reasons Acme shares are trending across social media", "https://yahoo.com/5"),
        ("[Reuters] Acme shares climb for fifth straight session on heavy buzz", "https://reuters.com/6"),
    ];
    for (i, (title, url)) in burst_headlines.iter().enumerate() {
        rows.push(TextEvidenceRecord {
            id: format!("burst_{i}"),
            symbol: "ACME".into(),
            source: "finnhub".into(),
            published_at: now_ts - (i as i64) * 3_600,
            title_or_text: (*title).to_string(),
            url: Some((*url).to_string()),
            raw_tone: None,
        });
    }

    let vel = compute_news_velocity_stats(&rows, "finnhub", "ACME", "Acme", &[], now_ts);
    assert_eq!(vel.status, MetricStatus::Ok);
    assert_eq!(vel.unique_clusters_3d, Some(6), "canonical URL duplicate must collapse");
    assert_eq!(vel.raw_articles_3d, Some(7));
    assert!(vel.distinct_publishers_3d.unwrap() >= 4);
    assert!(vel.percentile_90d.unwrap() >= 95.0);
    assert!(vel.poisson_tail_p.unwrap() <= 0.005);
    assert_eq!(vel.dominant_event_type.as_deref(), Some("unclassified_narrative"));
    assert_eq!(vel.catalyst_share_pct, Some(0.0));

    let chatter = compute_retail_chatter_stats(&[], true);
    let mut flags = Vec::new();
    append_v3_empirical_flags(&mut flags, &vel, &chatter, None, None);
    assert!(flags.contains(&"news_volume_spike".to_string()));
    assert!(flags.contains(&"news_narrative_spike_no_catalyst".to_string()));

    // Verify deterministic event classifier across hard catalyst types
    assert_eq!(
        classify_headline_event_type("Acme Q4 earnings beat EPS estimates", "2026-12-04", &[]),
        "earnings_guidance"
    );
    assert_eq!(
        classify_headline_event_type("DOJ launches antitrust investigation into Acme", "2026-12-04", &[]),
        "regulatory_legal"
    );
    assert_eq!(
        classify_headline_event_type("Acme founder and former CEO passes away at 89", "2026-12-04", &[]),
        "executive_obituary_cultural"
    );
}

#[test]
fn wikipedia_obituary_spike_is_suppressed_without_financial_co_movement() {
    let rows: Vec<DailyMetricRow> = (0..45)
        .map(|i| DailyMetricRow {
            symbol: "OBIT".into(),
            trade_date: format!("2026-{:02}-{:02}", 10 + (i / 28), (i % 28) + 1),
            wiki_views: Some(if i >= 38 { 80_000 } else { 10_000 }),
            gdelt_vol_share: None,
            gdelt_tone: None,
            finra_short_vol: None,
            finra_total_vol: None,
            finra_short_ratio: None,
            close_price: None,
            analyst_buy_pct: None,
            analyst_count: None,
            updated_at: 0,
        })
        .collect();

    let mut wiki = compute_wiki_stats(&rows, Some("Obit_Corp".into()), "OBIT", "Obit Corp", false);
    assert!(wiki.percentile_90d.unwrap() >= 90.0);

    let now_ts = Utc.with_ymd_and_hms(2026, 12, 4, 12, 0, 0).unwrap().timestamp();
    let mw_json = r#"{
      "query": {
        "pages": [{
          "title": "Obit Corp",
          "categories": [{"title": "Category:American companies"}, {"title": "Category:2026 deaths"}],
          "revisions": [{
            "timestamp": "2026-12-03T10:00:00Z",
            "comment": "Updated after founder passed away yesterday",
            "tags": []
          }]
        }]
      }
    }"#;
    let audit = wikipedia::parse_wiki_spike_audit_json(mw_json, "OBIT", "Obit_Corp", now_ts).unwrap();
    assert!(audit.is_obituary_or_bio);

    // Without financial co-movement -> suppress `wiki_attention_spike`
    apply_wiki_spike_filter(&mut wiki, Some(&audit), false);
    assert_eq!(wiki.spike_context, Some(WikiSpikeContext::ObituaryOrBiography));

    let gdelt = compute_gdelt_stats(&[]);
    let finra = compute_finra_short_stats(&[]);
    let ins = compute_insider_stats(&[], false, true, 0);
    let pm = compute_prediction_markets_stats(&[]);
    let flags = compute_empirical_flags(&wiki, &gdelt, &finra, &ins, &pm);
    assert!(!flags.contains(&"wiki_attention_spike".to_string()));

    // With financial co-movement -> confirm financial spike and emit flag!
    let mut wiki_fin = compute_wiki_stats(&rows, Some("Obit_Corp".into()), "OBIT", "Obit Corp", false);
    apply_wiki_spike_filter(&mut wiki_fin, Some(&audit), true);
    assert_eq!(wiki_fin.spike_context, Some(WikiSpikeContext::ConfirmedFinancial));
    let flags_fin = compute_empirical_flags(&wiki_fin, &gdelt, &finra, &ins, &pm);
    assert!(flags_fin.contains(&"wiki_attention_spike".to_string()));
}

#[test]
fn finra_holiday_gdelt_safe_query_apewisdom_and_eps_revisions_work() {
    // FINRA US market holiday & ET cutoff
    assert!(finra::is_us_market_holiday(NaiveDate::from_ymd_opt(2026, 11, 26).unwrap()));
    assert!(!finra::is_us_market_holiday(NaiveDate::from_ymd_opt(2026, 11, 27).unwrap()));
    // At 2026-12-04 16:00 UTC (= 11:00 EST, before 19:00 EST cutoff), latest expected file is 2026-12-03
    let before_cutoff = Utc.with_ymd_and_hms(2026, 12, 4, 16, 0, 0).unwrap();
    assert_eq!(
        finra::latest_expected_finra_trade_date(before_cutoff),
        NaiveDate::from_ymd_opt(2026, 12, 3).unwrap()
    );

    // GDELT safe query omits short/ambiguous tickers and adds sourcelang:english
    let q_short = gdelt::build_safe_gdelt_query("F", "Ford Motor");
    assert!(q_short.contains("sourcelang:english"));
    assert!(!q_short.contains("\"F\""));
    let q_ambig = gdelt::build_safe_gdelt_query("META", "Meta Platforms");
    assert!(!q_ambig.contains("\"META\""));
    assert!(q_ambig.contains("Meta Platforms"));

    // ApeWisdom parsing
    let ape_json = r#"{"results":[
      {"rank":4,"ticker":"NVDA","mentions":"420","upvotes":"3100","rank_24h_ago":"19","mentions_24h_ago":"150"}
    ]}"#;
    let ape_rows = apewisdom::parse_apewisdom_json(ape_json, "2026-12-04", 1_796_300_000).unwrap();
    assert_eq!(ape_rows.len(), 1);
    assert_eq!(ape_rows[0].rank, Some(4));
    assert_eq!(ape_rows[0].mentions_24h, Some(420));
    let chatter = compute_retail_chatter_stats(&ape_rows, true);
    assert_eq!(chatter.status, MetricStatus::Ok);
    assert_eq!(chatter.rank, Some(4));

    // Local EPS revision snapshots + near-zero denominator guard
    let snaps = vec![
        EpsEstimateSnapshotRecord {
            symbol: "QUAL".into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-11-04".into(),
            eps_estimate: 2.00,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "QUAL".into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-12-04".into(),
            eps_estimate: 2.12,
            revenue_est: None,
        },
    ];
    let rev = compute_eps_revision_stats(&snaps, Some("2027Q1"));
    assert_eq!(rev.status, MetricStatus::Ok);
    assert!((rev.rev_30d_pct.unwrap() - 6.0).abs() < 0.01);

    let near_zero_snaps = vec![
        EpsEstimateSnapshotRecord {
            symbol: "ZERO".into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-11-04".into(),
            eps_estimate: 0.02,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "ZERO".into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-12-04".into(),
            eps_estimate: 0.08,
            revenue_est: None,
        },
    ];
    let rev_z = compute_eps_revision_stats(&near_zero_snaps, Some("2027Q1"));
    assert!(rev_z.rev_30d_pct.is_none());
    assert_eq!(rev_z.confidence_flag.as_deref(), Some("near_zero_eps_denominator"));
}

#[tokio::test]
async fn migration_0004_tables_and_issuer_replace_roundtrip() {
    let db = Db::open_in_memory().await.unwrap();
    db.upsert_ticker(&TickerRecord {
        symbol: "BRK.B".into(),
        name: "Berkshire Hathaway".into(),
        cik: Some("0001067983".into()),
        wiki_slug: Some("Berkshire_Hathaway".into()),
        trends_query: None,
        gdelt_query: None,
        is_macro_etf: false,
        added_at: 1_796_000_000,
    })
    .await
    .unwrap();

    // Verify stale poisoned rows are purged when replace_insider_transactions_for_symbol runs with empty verified vec
    let poisoned = edgar::parse_form4_xml(
        r#"<ownershipDocument><reportingOwner><reportingOwnerId><rptOwnerName>BERKSHIRE</rptOwnerName></reportingOwnerId></reportingOwner><nonDerivativeTable><nonDerivativeTransaction><transactionDate><value>2026-11-20</value></transactionDate><transactionCoding><transactionCode>P</transactionCode></transactionCoding><transactionAmounts><transactionShares><value>100</value></transactionShares><transactionPricePerShare><value>50</value></transactionPricePerShare></transactionAmounts></nonDerivativeTransaction></nonDerivativeTable></ownershipDocument>"#,
        "acc_old",
        "BRK.B",
        "2026-11-21",
    );
    db.upsert_insider_transactions(&poisoned).await.unwrap();
    assert_eq!(db.get_insider_transactions("BRK.B", "2026-09-01").await.unwrap().len(), 1);

    db.replace_insider_transactions_for_symbol("BRK.B", "2026-09-01", &[])
        .await
        .unwrap();
    assert!(db.get_insider_transactions("BRK.B", "2026-09-01").await.unwrap().is_empty());
}
