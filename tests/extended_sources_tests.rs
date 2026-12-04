use crowd_vs_cash::db::repo::{AnalystRecommendationRecord, CftcCotRecord};
use crowd_vs_cash::db::Db;
use crowd_vs_cash::sources::{cftc, edgar, finnhub, social};
use crowd_vs_cash::stats::{
    append_extended_empirical_flags, compute_analyst_rating_stats, compute_cftc_cot_stats,
    compute_earnings_stats, compute_sec_fundamentals_stats,
};

#[test]
fn parses_finnhub_recommendations_and_flags_crowded_buy() {
    let json = r#"[
      {"symbol":"NVDA","period":"2026-11-01","strongBuy":25,"buy":41,"hold":2,"sell":1,"strongSell":0},
      {"symbol":"NVDA","period":"2026-12-01","strongBuy":21,"buy":37,"hold":11,"sell":1,"strongSell":1}
    ]"#;
    let rows = finnhub::parse_recommendations_json(json, "nvda").unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].period, "2026-12-01", "must sort newest first");

    let st = compute_analyst_rating_stats(&rows);
    assert_eq!(st.total_analysts, Some(71));
    assert!((st.buy_pct.unwrap() - 81.69).abs() < 0.01);
    // Nov: 66/69 = 95.65% -> Dec 81.69% => ~ -13.96pp
    assert!((st.buy_pct_delta_1m_pp.unwrap() - (-13.96)).abs() < 0.02);

    let mut flags = Vec::new();
    append_extended_empirical_flags(&mut flags, Some(&st), None);
    assert!(flags.is_empty(), "81.7% buy must not trip the 85% crowded threshold");

    let crowded = vec![AnalystRecommendationRecord {
        symbol: "X".into(),
        period: "2026-12-01".into(),
        strong_buy: 10,
        buy: 8,
        hold: 1,
        sell: 0,
        strong_sell: 0,
        updated_at: 0,
    }];
    let st2 = compute_analyst_rating_stats(&crowded);
    let mut flags2 = Vec::new();
    append_extended_empirical_flags(&mut flags2, Some(&st2), None);
    assert!(flags2.contains(&"analyst_crowded_buy".to_string()));
}

#[test]
fn parses_finnhub_earnings_calendar_quote_and_news() {
    let surprises = r#"[
      {"symbol":"NVDA","estimate":2.5252,"actual":2.68,"period":"2026-09-30","surprise":0.1548,"surprisePercent":6.1302,"year":2027,"quarter":3},
      {"symbol":"NVDA","estimate":2.20,"actual":2.10,"period":"2026-06-30","surprise":-0.10,"surprisePercent":-4.5,"year":2027,"quarter":2}
    ]"#;
    let mut rows = finnhub::parse_earnings_surprises_json(surprises, "NVDA").unwrap();
    assert_eq!(rows.len(), 2);

    let cal = r#"{"earningsCalendar":[
      {"symbol":"NVDA","date":"2099-02-23","hour":"amc","quarter":4,"year":2027,"epsEstimate":2.9375,"epsActual":null,"revenueEstimate":133377095853,"revenueActual":null},
      {"symbol":"NVDA","date":"2026-11-17","hour":"amc","quarter":3,"year":2027,"epsEstimate":2.5252,"epsActual":2.68,"revenueEstimate":111294878734,"revenueActual":115844000000}
    ]}"#;
    let upcoming = finnhub::parse_earnings_calendar_json(cal, "NVDA", "2026-12-04").unwrap();
    assert_eq!(upcoming.len(), 1, "reported/past calendar rows must be dropped");
    rows.extend(upcoming);

    let st = compute_earnings_stats(&rows);
    assert_eq!(st.beats_count, Some(1));
    assert_eq!(st.misses_count, Some(1));
    let next = st.upcoming.unwrap();
    assert_eq!(next.date, "2099-02-23");
    assert_eq!(next.hour.as_deref(), Some("amc"));

    let quote = r#"{"c":150.57,"d":-1.15,"dp":-0.758,"h":152.33,"l":146.1,"o":146.17,"pc":151.72,"t":1796331600}"#;
    let q = finnhub::parse_quote_json(quote, "nvda").unwrap().unwrap();
    assert_eq!(q.symbol, "NVDA");
    assert!((q.price - 150.57).abs() < 1e-9);
    assert!(finnhub::parse_quote_json(r#"{"c":0,"d":null,"dp":null,"h":0,"l":0,"o":0,"pc":0,"t":0}"#, "BAD")
        .unwrap()
        .is_none());

    let news = r#"[{"category":"company","datetime":1796362560,"headline":"Asian shares fall &amp; Nvidia zigzags","id":144343617,"related":"NVDA","source":"Yahoo","summary":"...","url":"https://example.com/a"}]"#;
    let items = finnhub::parse_company_news_json(news, "NVDA", 5).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].source, "finnhub");
    assert!(items[0].title_or_text.starts_with("[Yahoo] "));
    assert!(items[0].title_or_text.contains("& Nvidia"));
}

#[test]
fn parses_cftc_cot_and_computes_percentile_flag() {
    let json = r#"[
      {"cftc_contract_market_code":"13874A","contract_market_name":"E-MINI S&P 500","report_date_as_yyyy_mm_dd":"2026-11-24T00:00:00.000","open_interest_all":"3314897","noncomm_positions_long_all":"305699","noncomm_positions_short_all":"341919","comm_positions_long_all":"1886007","comm_positions_short_all":"1700000"},
      {"cftc_contract_market_code":"13874A","contract_market_name":"E-MINI S&P 500","report_date_as_yyyy_mm_dd":"2026-11-17T00:00:00.000","open_interest_all":"3244953","noncomm_positions_long_all":"259143","noncomm_positions_short_all":"327989"}
    ]"#;
    let rows = cftc::parse_cftc_cot_json(json).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].report_date, "2026-11-17", "must sort ascending");
    assert!((rows[1].noncomm_net - (305_699.0 - 341_919.0)).abs() < 1e-6);

    assert_eq!(cftc::cot_contract_for_symbol("spy").map(|c| c.0), Some("13874A"));
    assert!(cftc::cot_contract_for_symbol("NVDA").is_none());

    // 30 weeks of rising spec net -> latest is top decile
    let series: Vec<CftcCotRecord> = (0..30)
        .map(|i| CftcCotRecord {
            contract_code: "088691".into(),
            report_date: format!("2026-{:02}-{:02}", 1 + i / 4, 1 + (i % 4) * 7),
            market_name: "GOLD".into(),
            open_interest: 500_000.0,
            noncomm_long: 100_000.0 + i as f64 * 5_000.0,
            noncomm_short: 50_000.0,
            noncomm_net: 50_000.0 + i as f64 * 5_000.0,
            comm_long: None,
            comm_short: None,
            updated_at: 0,
        })
        .collect();
    let st = compute_cftc_cot_stats(&series, "088691", "GOLD");
    assert_eq!(st.sample_weeks, 30);
    assert!(st.percentile_52w.unwrap() >= 90.0);
    assert!((st.noncomm_net_4w_change_contracts.unwrap() - 20_000.0).abs() < 1e-6);

    let mut flags = Vec::new();
    append_extended_empirical_flags(&mut flags, None, Some(&st));
    assert!(flags.contains(&"cftc_spec_net_top_decile".to_string()));

    // Sample guard: < 26 weeks must null percentile and not flag
    let st_short = compute_cftc_cot_stats(&series[..10], "088691", "GOLD");
    assert!(st_short.percentile_52w.is_none());
    let mut flags_short = Vec::new();
    append_extended_empirical_flags(&mut flags_short, None, Some(&st_short));
    assert!(flags_short.is_empty());
}

#[test]
fn parses_sec_xbrl_quarters_and_skips_ytd_cumulative() {
    let json = r#"{
      "entityName": "TEST CORP",
      "facts": {
        "us-gaap": {
          "RevenueFromContractWithCustomerExcludingAssessedTax": {
            "units": {"USD": [
              {"start":"2025-04-28","end":"2025-07-27","val":40000000000,"fp":"Q2","form":"10-Q","filed":"2025-08-27","frame":"CY2025Q2"},
              {"start":"2026-04-27","end":"2026-07-26","val":60000000000,"fp":"Q2","form":"10-Q","filed":"2026-08-26","frame":"CY2026Q2"},
              {"start":"2026-01-26","end":"2026-07-26","val":110000000000,"fp":"Q2","form":"10-Q","filed":"2026-08-26"},
              {"start":"2025-01-27","end":"2026-01-25","val":180000000000,"fp":"FY","form":"10-K","filed":"2026-02-25","frame":"CY2025"}
            ]}
          },
          "EarningsPerShareDiluted": {
            "units": {"USD/shares": [
              {"start":"2026-04-27","end":"2026-07-26","val":2.46,"fp":"Q2","form":"10-Q","filed":"2026-08-26","frame":"CY2026Q2"},
              {"start":"2026-01-26","end":"2026-07-26","val":4.85,"fp":"Q2","form":"10-Q","filed":"2026-08-26"}
            ]}
          }
        }
      }
    }"#;
    let rows = edgar::parse_xbrl_company_facts_json(json, "test").unwrap();
    assert_eq!(rows.len(), 3, "6-month YTD figure must be skipped");
    let latest_q = rows
        .iter()
        .find(|r| r.period_end == "2026-07-26" && r.fiscal_period == "Q2")
        .unwrap();
    assert_eq!(latest_q.revenue_usd, Some(60_000_000_000.0));
    assert_eq!(latest_q.eps_diluted, Some(2.46));

    let st = compute_sec_fundamentals_stats(&rows);
    assert_eq!(st.latest_quarterly_eps_diluted_usd, Some(2.46));
    assert!((st.yoy_revenue_growth_pct.unwrap() - 50.0).abs() < 1e-6);
}

#[test]
fn extracts_material_sec_filings_and_rss_feeds() {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let subs = format!(
        r#"{{"filings":{{"recent":{{
          "accessionNumber":["0001045810-26-000100","0001045810-26-000099","0001045810-26-000098"],
          "filingDate":["{today}","{today}","{today}"],
          "form":["8-K","4","SC 13D"],
          "primaryDocument":["nvda-8k.htm","xslF345X05/form4.xml","sc13d.htm"],
          "items":[["2.02","9.01"],"",[]],
          "primaryDocDescription":["8-K","FORM 4","SC 13D"]
        }}}}}}"#
    );
    let items = edgar::parse_submissions_material_filings(&subs, "NVDA", 1_045_810).unwrap();
    assert_eq!(items.len(), 2, "Form 4 must be excluded from material filings");
    assert!(items[0].title_or_text.contains("2.02 Earnings / Results of Operations"));
    assert!(items[0]
        .url
        .as_deref()
        .unwrap()
        .ends_with("/1045810/000104581026000100/nvda-8k.htm"));
    assert!(items[1].title_or_text.contains("Activist"));

    let yahoo = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <item>
    <title>Nvidia stock slips as hyperscalers trim capex</title>
    <link>https://finance.yahoo.com/news/nvda-1.html</link>
    <pubDate>Thu, 03 Dec 2026 14:30:00 +0000</pubDate>
  </item>
</channel></rss>"#;
    let y = social::parse_rss_feed(yahoo, "nvda", "yahoo_rss", "yahoo_rss", 5);
    assert_eq!(y.len(), 1);
    assert_eq!(y[0].source, "yahoo_rss");
    assert_eq!(y[0].symbol, "NVDA");
}

#[tokio::test]
async fn migration_0002_tables_roundtrip() {
    let db = Db::open_in_memory().await.unwrap();
    db.upsert_cftc_cot_reports(&[CftcCotRecord {
        contract_code: "088691".into(),
        report_date: "2026-11-24".into(),
        market_name: "GOLD".into(),
        open_interest: 521_746.0,
        noncomm_long: 200_687.0,
        noncomm_short: 49_302.0,
        noncomm_net: 151_385.0,
        comm_long: None,
        comm_short: None,
        updated_at: 0,
    }])
    .await
    .unwrap();
    let rows = db.get_cftc_cot_reports("088691", 52).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].market_name, "GOLD");
}
