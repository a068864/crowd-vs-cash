#![expect(
    clippy::too_many_lines,
    reason = "integration test fixtures and scenario assertions exceed production line budget"
)]

use std::collections::HashSet;

use chrono::{Months, Utc};
use crowd_vs_cash::db::repo::{
    AnalystRecommendationRecord, CftcCotRecord, Form4TxClass, SecAcuteEventKind, TickerMetadata,
};
use crowd_vs_cash::sources::{
    apewisdom, cftc, clean_snippet, edgar, finnhub, finra, fred, kalshi, normalize_headline_tokens,
    polymarket, social, wikipedia,
};
use crowd_vs_cash::stats::{
    EmpiricalFlagInputs, compute_analyst_rating_stats, compute_cftc_cot_stats,
    compute_earnings_stats, compute_insider_stats, compute_sec_fundamentals_stats,
    compute_valuation_stats, evaluate_empirical_flags,
};

mod common;

#[test]
fn parses_sec_form4_open_market_only_and_10b5_1() {
    let xml = r#"<?xml version="1.0"?>
<ownershipDocument>
  <aff10b5One>1</aff10b5One>
  <reportingOwner>
    <reportingOwnerId>
      <rptOwnerName>JANE DOE</rptOwnerName>
    </reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>1</isDirector>
      <isOfficer>1</isOfficer>
      <officerTitle>Chief Financial Officer</officerTitle>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-20</value></transactionDate>
      <transactionCoding><transactionCode>P</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>1000</value></transactionShares>
        <transactionPricePerShare><value>125.50</value></transactionPricePerShare>
      </transactionAmounts>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-21</value></transactionDate>
      <transactionCoding><transactionCode>A</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>5000</value></transactionShares>
        <transactionPricePerShare><value>0</value></transactionPricePerShare>
      </transactionAmounts>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-22</value></transactionDate>
      <transactionCoding><transactionCode>F</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>800</value></transactionShares>
        <transactionPricePerShare><value>130.00</value></transactionPricePerShare>
      </transactionAmounts>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-23</value></transactionDate>
      <transactionCoding><transactionCode>S</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>2500.5</value></transactionShares>
        <transactionPricePerShare><value>132.00</value></transactionPricePerShare>
      </transactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
</ownershipDocument>"#;

    let rows = edgar::parse_form4_xml_strict(
        xml,
        "0001234567-26-000001",
        "NVDA",
        None,
        "2026-11-24",
        false,
    )
    .transactions;
    assert_eq!(
        rows.len(),
        4,
        "P/S open-market trades plus classification-bearing A/F noise lines"
    );
    assert_eq!(rows[0].tx_code, "P");
    assert_eq!(rows[0].insider_name, "JANE DOE");
    assert_eq!(rows[0].insider_title, "Chief Financial Officer, Director");
    assert!((rows[0].usd_value - 125_500.0).abs() < 1e-6);
    assert!(rows[0].is_10b5_1);
    assert!(!rows[0].is_tax_withholding);
    assert_eq!(rows[0].pre_tx_shares, None);

    // Award line: zero reported price is kept with zero value for noise accounting.
    assert_eq!(rows[1].tx_code, "A");
    assert_eq!(rows[1].price, 0.0);
    assert_eq!(rows[1].usd_value, 0.0);
    assert!(!rows[1].is_tax_withholding);

    // Tax-withholding line: classified; document-level aff10b5One smears onto every
    // unlinked line in the document (existing semantic), so the plan flag is true too.
    assert_eq!(rows[2].tx_code, "F");
    assert!(rows[2].is_tax_withholding);
    assert!(rows[2].is_plan_flagged);

    assert_eq!(rows[3].tx_code, "S");
    assert!((rows[3].usd_value - 330_066.0).abs() < 1e-6);
    assert!(rows[3].is_10b5_1);
    assert!(rows[3].is_plan_flagged);
    assert!(!rows[3].is_footnote_10b5_1);
}

#[test]
fn form4_pre_tx_shares_adds_on_disposal_and_subtracts_on_acquisition() {
    let xml = r"
    <ownershipDocument>
      <issuer><issuerCik>0001045810</issuerCik></issuer>
      <reportingOwner>
        <reportingOwnerId><rptOwnerName>ALICE SMITH</rptOwnerName></reportingOwnerId>
        <reportingOwnerRelationship><isOfficer>1</isOfficer><officerTitle>CEO</officerTitle></reportingOwnerRelationship>
      </reportingOwner>
      <nonDerivativeTable>
        <nonDerivativeTransaction>
          <transactionDate><value>2026-03-01</value></transactionDate>
          <transactionCoding><transactionCode>S</transactionCode></transactionCoding>
          <transactionAmounts>
            <transactionShares><value>1000</value></transactionShares>
            <transactionPricePerShare><value>50.0</value></transactionPricePerShare>
          </transactionAmounts>
          <postTransactionAmounts>
            <sharesOwnedFollowingTransaction><value>0</value></sharesOwnedFollowingTransaction>
          </postTransactionAmounts>
        </nonDerivativeTransaction>
        <nonDerivativeTransaction>
          <transactionDate><value>2026-03-02</value></transactionDate>
          <transactionCoding><transactionCode>P</transactionCode></transactionCoding>
          <transactionAmounts>
            <transactionShares><value>200</value></transactionShares>
            <transactionPricePerShare><value>50.0</value></transactionPricePerShare>
          </transactionAmounts>
          <postTransactionAmounts>
            <sharesOwnedFollowingTransaction><value>1200</value></sharesOwnedFollowingTransaction>
          </postTransactionAmounts>
        </nonDerivativeTransaction>
      </nonDerivativeTable>
    </ownershipDocument>
    ";
    let rows =
        edgar::parse_form4_xml_strict(xml, "NVDA", "0001-26-0001", None, "2026-03-03", false)
            .transactions;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].tx_code, "S");
    assert_eq!(rows[0].pre_tx_shares, Some(1000.0));
    assert_eq!(rows[1].tx_code, "P");
    assert_eq!(rows[1].pre_tx_shares, Some(1000.0));
}

#[test]
fn parses_finra_post_feb_2026_fractional_shares() {
    let txt = "\
Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market
20261023|NVDA|12345678.250000|1234.500000|24691356.500000|B,Q,N
20261023|TSLA|9876543.125|0|16460905.208333|Q,N
2
";
    let mut filter = HashSet::new();
    filter.insert("NVDA".to_string());
    let rows = finra::parse_finra_short_vol_txt(txt, Some(&filter));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].trade_date, "2026-10-23");
    assert_eq!(rows[0].symbol, "NVDA");
    assert!((rows[0].short_vol - 12_345_678.25).abs() < 1e-6);
    assert!((rows[0].short_ratio - 0.5).abs() < 1e-6);

    // Share-class ticker variants (BRK.B / BRKB) map back to requested canonical BRK-B
    let share_class_txt = "\
Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market
20261023|BRK.B|1000000|0|2000000|N
20261024|BRKB|1200000|0|2000000|N
";
    let mut sc_filter = HashSet::new();
    sc_filter.insert("BRK-B".to_string());
    let sc_rows = finra::parse_finra_short_vol_txt(share_class_txt, Some(&sc_filter));
    assert_eq!(sc_rows.len(), 2);
    assert!(sc_rows.iter().all(|r| r.symbol == "BRK-B"));
}

#[test]
fn parses_wiki_pageviews_json() {
    let json = r#"{
      "items": [
        {"project":"en.wikipedia","article":"Nvidia","granularity":"daily","timestamp":"2026110100","views":42000},
        {"project":"en.wikipedia","article":"Nvidia","granularity":"daily","timestamp":"2026110200","views":51500}
      ]
    }"#;
    let pts = wikipedia::parse_wiki_pageviews_json(json).unwrap();
    assert_eq!(pts.len(), 2);
    assert_eq!(pts[0], ("2026-11-01".to_string(), 42_000));
    assert_eq!(pts[1], ("2026-11-02".to_string(), 51_500));
}

#[test]
fn parses_polymarket_kalshi_and_social_fixtures() {
    let poly = r#"{
      "events": [{
        "slug": "fed-rate-cut-dec",
        "title": "Fed rate decision",
        "markets": [{
          "id": "999",
          "slug": "fed-cut-25bps",
          "question": "Will the Fed cut rates by 25 bps?",
          "outcomePrices": "[\"0.64\", \"0.36\"]",
          "clobTokenIds": "[\"111111111111111111111111\", \"222222222222222222222222\"]",
          "volumeNum": 1500000.0,
          "bestBid": "0.62",
          "bestAsk": "0.66",
          "oneDayPriceChange": "-0.03",
          "volume24hr": "24000",
          "endDate": "2999-01-01T00:00:00Z",
          "active": true,
          "closed": false
        }]
      }]
    }"#;
    let p_hits = polymarket::parse_gamma_search_json(poly).unwrap();
    assert_eq!(p_hits.len(), 1);
    assert_eq!(p_hits[0].external_id, "111111111111111111111111");
    assert!((p_hits[0].yes_prob.unwrap() - 0.64).abs() < 1e-6);
    assert!((p_hits[0].signals.bid_ask_spread.unwrap() - 0.04).abs() < 1e-6);
    assert_eq!(p_hits[0].signals.price_change_24h, Some(-0.03));
    assert_eq!(p_hits[0].signals.volume_24h, Some(24_000.0));
    assert!(p_hits[0].signals.days_to_close.is_some());

    let kalshi_ev = r#"{
      "events": [{
        "event_ticker": "KXFED-26DEC",
        "series_ticker": "KXFED",
        "title": "Fed Funds Rate Dec 2026",
        "markets": [{
          "ticker": "KXFED-26DEC-T4.25",
          "event_ticker": "KXFED-26DEC",
          "title": "Fed rate above 4.25%",
          "yes_bid": 40,
          "yes_ask": 44,
          "volume": 85000
        }]
      }]
    }"#;
    let k_hits = kalshi::parse_kalshi_events_filtered(kalshi_ev, "fed").unwrap();
    assert_eq!(k_hits.len(), 1);
    assert!((k_hits[0].yes_prob.unwrap() - 0.42).abs() < 1e-6);

    let rss = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <item>
    <title>Nvidia shares surge as AI spending accelerates - Reuters</title>
    <link>https://news.google.com/rss/articles/abc</link>
    <pubDate>Thu, 03 Dec 2026 14:30:00 GMT</pubDate>
  </item>
</channel></rss>"#;
    let gnews = social::parse_rss_feed(rss, "NVDA", "google_news", "gnews", 5);
    assert_eq!(gnews.len(), 1);
    assert_eq!(gnews[0].source, "google_news");
    assert!(gnews[0].title_or_text.contains("Reuters"));

    let sa_rss = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <item>
    <title><![CDATA[Nvidia: AI Data Center Demand &amp; Margin Outlook]]></title>
    <link>https://seekingalpha.com/article/4700001-nvidia-ai-data-center</link>
    <pubDate>Thu, 03 Dec 2026 16:00:00 -0500</pubDate>
  </item>
</channel></rss>"#;
    let sa_items = social::parse_seeking_alpha_rss(sa_rss, "nvda", 5);
    assert_eq!(sa_items.len(), 1);
    assert_eq!(sa_items[0].symbol, "NVDA");
    assert_eq!(sa_items[0].source, "seeking_alpha");
    assert_eq!(sa_items[0].id.len(), 24);
    assert_eq!(
        sa_items[0].url.as_deref(),
        Some("https://seekingalpha.com/article/4700001-nvidia-ai-data-center")
    );
    assert_eq!(
        sa_items[0].title_or_text,
        "Nvidia: AI Data Center Demand & Margin Outlook"
    );
}

#[test]
fn kalshi_integer_cent_fields_convert_one_cent_to_one_percent() {
    let body = r#"{"markets":[{
        "ticker":"KXTEST-26DEC",
        "yes_bid":1.0,
        "yes_ask":2.0,
        "last_price":1.0
    }]}"#;
    let markets = kalshi::parse_kalshi_markets_json(body, "").unwrap();
    assert_eq!(markets.len(), 1);
    assert!((markets[0].yes_prob.unwrap() - 0.015).abs() < 1e-9);

    let candles = format!(
        "{{\"candlesticks\":[{{\"end_period_ts\":{},\"price\":{{\"close\":1.0}}}}]}}",
        1_800_000_000_i64 - 86_400
    );
    let (delta_24h, _, _) = kalshi::parse_kalshi_candle_deltas(&candles, 0.02, 1_800_000_000);
    assert!((delta_24h.unwrap() - 0.01).abs() < 1e-9);
}

#[test]
fn kalshi_recent_candle_cannot_become_its_own_24h_baseline() {
    let now = 1_800_000_000;
    let recent = format!(
        "{{\"candlesticks\":[{{\"end_period_ts\":{},\"price\":{{\"close\":50.0}}}}]}}",
        now - 300
    );
    assert_eq!(
        kalshi::parse_kalshi_candle_deltas(&recent, 0.5, now),
        (None, None, None)
    );

    let valid = format!(
        "{{\"candlesticks\":[{{\"end_period_ts\":{},\"price\":{{\"close\":40.0}}}}]}}",
        now - 86_400
    );
    let (delta, _, _) = kalshi::parse_kalshi_candle_deltas(&valid, 0.5, now);
    assert!((delta.unwrap() - 0.1).abs() < 1e-9);
}

#[test]
fn errors_on_malformed_json_in_parsers() {
    assert!(polymarket::parse_gamma_search_json("not-json").is_err());
    assert!(polymarket::parse_gamma_search_json("{\"events\":null}").is_err());
    assert!(kalshi::parse_kalshi_events_filtered("{broken", "fed").is_err());
}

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

    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        analyst_ratings: Some(&st),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        flags.is_empty(),
        "81.7% buy must not trip the 85% crowded threshold"
    );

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
    let flags2 = evaluate_empirical_flags(&EmpiricalFlagInputs {
        analyst_ratings: Some(&st2),
        ..EmpiricalFlagInputs::default()
    });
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
    assert_eq!(
        upcoming.len(),
        1,
        "reported/past calendar rows must be dropped"
    );
    rows.extend(upcoming);
    assert!(finnhub::parse_earnings_calendar_json("{}", "NVDA", "2026-12-04").is_err());
    assert!(
        finnhub::parse_earnings_calendar_json(
            "{\"error\":\"temporarily unavailable\"}",
            "NVDA",
            "2026-12-04"
        )
        .is_err()
    );
    assert!(
        finnhub::parse_earnings_calendar_json("{\"earningsCalendar\":[]}", "NVDA", "2026-12-04")
            .unwrap()
            .is_empty()
    );

    let st = compute_earnings_stats(&rows, None);
    assert_eq!(st.beats_count, Some(1));
    assert_eq!(st.misses_count, Some(1));
    let next = st.upcoming.unwrap();
    assert_eq!(next.date, "2099-02-23");
    assert_eq!(next.hour.as_deref(), Some("amc"));

    let quote = r#"{"c":150.57,"d":-1.15,"dp":-0.758,"h":152.33,"l":146.1,"o":146.17,"pc":151.72,"t":1796331600}"#;
    let q = finnhub::parse_quote_json(quote, "nvda").unwrap().unwrap();
    assert_eq!(q.symbol, "NVDA");
    assert!((q.price - 150.57).abs() < 1e-9);
    assert!(
        finnhub::parse_quote_json(
            r#"{"c":0,"d":null,"dp":null,"h":0,"l":0,"o":0,"pc":0,"t":0}"#,
            "BAD"
        )
        .unwrap()
        .is_none()
    );

    let news = r#"[{"category":"company","datetime":1796362560,"headline":"Asian shares fall &amp; Nvidia zigzags","id":144343617,"related":"NVDA","source":"Yahoo","summary":"...","url":"https://example.com/a"}]"#;
    let items = finnhub::parse_company_news_json(news, "NVDA", 5).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].source, "finnhub");
    assert!(items[0].title_or_text.starts_with("[Yahoo] "));
    assert!(items[0].title_or_text.contains("& Nvidia"));
}

#[test]
fn parses_cftc_cot_and_computes_52w_percentile() {
    let json = r#"[
      {"cftc_contract_market_code":"13874A","contract_market_name":"E-MINI S&P 500","report_date_as_yyyy_mm_dd":"2026-11-24T00:00:00.000","open_interest_all":"3314897","noncomm_positions_long_all":"305699","noncomm_positions_short_all":"341919","comm_positions_long_all":"1886007","comm_positions_short_all":"1700000"},
      {"cftc_contract_market_code":"13874A","contract_market_name":"E-MINI S&P 500","report_date_as_yyyy_mm_dd":"2026-11-17T00:00:00.000","open_interest_all":"3244953","noncomm_positions_long_all":"259143","noncomm_positions_short_all":"327989"}
    ]"#;
    let rows = cftc::parse_cftc_cot_json(json).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].report_date, "2026-11-17", "must sort ascending");
    assert!((rows[1].noncomm_net - (305_699.0 - 341_919.0)).abs() < 1e-6);

    // 30 weeks of rising spec net -> latest is top decile
    let series: Vec<CftcCotRecord> = (0..30)
        .map(|i| CftcCotRecord {
            contract_code: "088691".into(),
            report_date: format!("2026-{:02}-{:02}", 1 + i / 4, 1 + (i % 4) * 7),
            market_name: "GOLD".into(),
            open_interest: 500_000.0,
            noncomm_long: 100_000.0 + f64::from(i) * 5_000.0,
            noncomm_short: 50_000.0,
            noncomm_net: 50_000.0 + f64::from(i) * 5_000.0,
            comm_long: None,
            comm_short: None,
            updated_at: 0,
            ..Default::default()
        })
        .collect();
    let st = compute_cftc_cot_stats(&series, "088691", "GOLD");
    assert_eq!(st.sample_weeks, 30);
    assert!(st.percentile_52w.unwrap() >= 90.0);
    assert!((st.noncomm_net_4w_change_contracts.unwrap() - 20_000.0).abs() < 1e-6);

    // Sample guard: < 26 weeks must null percentile
    let st_short = compute_cftc_cot_stats(&series[..10], "088691", "GOLD");
    assert!(st_short.percentile_52w.is_none());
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
    assert_eq!(
        items.len(),
        2,
        "Form 4 must be excluded from material filings"
    );
    assert!(
        items[0]
            .title_or_text
            .contains("2.02 Earnings / Results of Operations")
    );
    assert!(
        items[0]
            .url
            .as_deref()
            .unwrap()
            .ends_with("/1045810/000104581026000100/nvda-8k.htm")
    );
    assert!(items[1].title_or_text.contains("Activist"));

    let yahoo = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <item>
    <title>Nvidia stock slips as hyperscalers trim capex</title>
    <link>https://finance.yahoo.com/news/nvda-1.html</link>
    <pubDate>Thu, 03 Dec 2026 14:30:00 +0000</pubDate>
  </item>
</channel></rss>"#;
    let y = social::parse_rss_feed(yahoo, "nvda", "yahoo", "yahoo_rss", 5);
    assert_eq!(y.len(), 1);
    assert_eq!(y[0].source, "yahoo");
    assert_eq!(y[0].symbol, "NVDA");
}

#[tokio::test]
async fn extended_sources_tables_roundtrip() {
    let db = common::db().await;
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
        ..Default::default()
    }])
    .await
    .unwrap();
    let rows = db.get_cftc_cot_reports("088691", 52).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].market_name, "GOLD");
}

#[test]
fn extracts_news_catalyst_queries_and_guards_candidate_matches() {
    use crowd_vs_cash::sources::polymarket::PredictionMarketCandidate;
    use crowd_vs_cash::sources::{candidate_matches_query, extract_news_catalyst_queries};

    let headlines = [
        "Nvidia CEO Jensen Huang warns of tighter China export controls - Reuters",
        "White House weighs stricter China export ban on Nvidia GPUs - Bloomberg",
        "Jensen Huang meets suppliers in Taipei amid AI demand - Yahoo Finance",
        "Wall Street analysts raise NVDA price target - Motley Fool",
        "Wall Street upbeat on NVDA earnings - Seeking Alpha",
    ];
    let kws = extract_news_catalyst_queries(&headlines, "NVDA", "Nvidia", 3);
    assert!(
        kws.iter().any(|k| k == "export controls"),
        "expected 'export controls' in {kws:?}"
    );
    assert!(
        kws.iter().any(|k| k == "Jensen Huang"),
        "expected 'Jensen Huang' in {kws:?}"
    );
    assert!(
        !kws.iter().any(|k| k.to_lowercase().contains("wall street")),
        "financial/media stopwords must be excluded: {kws:?}"
    );
    assert!(
        !kws.iter().any(|k| k.to_lowercase().contains("nvidia")),
        "subject company name must be excluded from catalyst queries: {kws:?}"
    );

    // Relevance guards for short tickers vs company/catalyst queries
    assert!(candidate_matches_query(
        "Will NVIDIA (NVDA) hit (HIGH) $200?",
        "NVDA",
        true
    ));
    assert!(candidate_matches_query(
        "Will SPY close above 600?",
        "SPY",
        true
    ));
    assert!(!candidate_matches_query(
        "Will a spy balloon enter US airspace?",
        "SPY",
        true
    ));
    assert!(!candidate_matches_query(
        "Will Red Sox win the World Series?",
        "SOX",
        true
    ));
    assert!(!candidate_matches_query(
        "Will Giant steps win?",
        "ANT",
        true
    ));
    assert!(candidate_matches_query(
        "Will US impose new China tariffs in 2026?",
        "China tariffs",
        false
    ));
    assert!(!candidate_matches_query(
        "Will China win the most gold medals?",
        "China tariffs",
        false
    ));

    // Kalshi volume_fp parsing
    let k_json = r#"{
      "markets": [{
        "ticker": "KXFED-27APR-T4.25",
        "event_ticker": "KXFED-27APR",
        "title": "Fed rate above 4.25%",
        "yes_bid_dollars": "0.40",
        "yes_ask_dollars": "0.44",
        "volume_fp": "125432.50"
      }]
    }"#;
    let parsed_k = kalshi::parse_kalshi_markets_json(k_json, "").unwrap();
    assert_eq!(parsed_k.len(), 1);
    assert_eq!(parsed_k[0].volume_usd, Some(125432.5));

    // Merged volume-first ranking: higher-volume news catalyst ranks ahead of thinner direct hit,
    // while capping to 1 contract per event URL.
    let merged = crowd_vs_cash::service::rank_and_dedupe_candidates(
        vec![
            (
                0,
                PredictionMarketCandidate {
                    venue: "polymarket".into(),
                    external_id: "tok_thin_direct".into(),
                    title: "Will NVIDIA (NVDA) hit $200?".into(),
                    yes_prob: Some(0.05),
                    volume_usd: Some(1_500.0),
                    end_date: None,
                    url: Some("https://polymarket.com/event/nvda-price".into()),
                    matched_query: Some("NVDA".into()),
                    signals: Default::default(),
                    sibling_count: 0,
                },
            ),
            (
                1,
                PredictionMarketCandidate {
                    venue: "polymarket".into(),
                    external_id: "tok_big_news".into(),
                    title: "Will US impose new China tariffs?".into(),
                    yes_prob: Some(0.45),
                    volume_usd: Some(950_000.0),
                    end_date: None,
                    url: Some("https://polymarket.com/event/china-tariffs".into()),
                    matched_query: Some("news: China tariffs".into()),
                    signals: Default::default(),
                    sibling_count: 0,
                },
            ),
            (
                1,
                PredictionMarketCandidate {
                    venue: "polymarket".into(),
                    external_id: "tok_big_news_dup_event".into(),
                    title: "Will US impose 50% China tariffs?".into(),
                    yes_prob: Some(0.20),
                    volume_usd: Some(400_000.0),
                    end_date: None,
                    url: Some("https://polymarket.com/event/china-tariffs".into()),
                    matched_query: Some("news: China tariffs".into()),
                    signals: Default::default(),
                    sibling_count: 0,
                },
            ),
            (
                0,
                PredictionMarketCandidate {
                    venue: "polymarket".into(),
                    external_id: "tok_board".into(),
                    title: "Another NVIDIA board member resignation?".into(),
                    yes_prob: Some(0.155),
                    volume_usd: Some(310_823.0),
                    end_date: None,
                    url: Some("https://polymarket.com/event/nvda-board".into()),
                    matched_query: Some("Nvidia".into()),
                    signals: Default::default(),
                    sibling_count: 0,
                },
            ),
        ],
        5,
    );
    assert_eq!(
        merged.len(),
        3,
        "duplicate event URL must collapse to highest-volume bucket"
    );
    assert_eq!(merged[0].external_id, "tok_big_news");
    assert_eq!(merged[1].external_id, "tok_board");
    assert_eq!(merged[2].external_id, "tok_thin_direct");
}

#[test]
fn parses_and_matches_kalshi_series_catalog_and_yes_sub_title() {
    let series_json = r#"{
      "series": [
        {"ticker":"KXEARNINGSMENTIONORCL","title":"What will Oracle say in their earnings call","tags":["Oracle","Earnings"],"volume_fp":"657140.00"},
        {"ticker":"KXORCLEPS","title":"Oracle GAAP diluted EPS","tags":["KPIs"],"volume_fp":"1685.00"},
        {"ticker":"KXORCLREV","title":"Oracle total revenue","tags":["KPIs"],"volume_fp":"1569.00"},
        {"ticker":"KXIPOOPENAI","title":"When will OPENAI Announce IPO?","tags":["AI"],"volume_fp":"1475454.00"},
        {"ticker":"OAIAGI","title":"OpenAI achieves AGI","tags":["AI"],"volume_fp":"0.00"},
        {"ticker":"KXMETAL","title":"Precious metals index","tags":["Commodities"],"volume_fp":"50000.00"}
      ]
    }"#;
    let catalog = kalshi::parse_kalshi_series_json(series_json).unwrap();
    assert_eq!(catalog.len(), 6);

    // Company-name match sorted by volume DESC
    let oracle_hits = kalshi::match_series_entries(&catalog, "Oracle", 8);
    assert_eq!(oracle_hits.len(), 3);
    assert_eq!(oracle_hits[0].ticker, "KXEARNINGSMENTIONORCL");
    assert_eq!(oracle_hits[1].ticker, "KXORCLEPS");
    assert_eq!(oracle_hits[2].ticker, "KXORCLREV");

    // Ticker pattern match finds ORCL series without false-matching META -> KXMETAL
    let orcl_hits = kalshi::match_series_entries(&catalog, "ORCL", 8);
    assert_eq!(orcl_hits.len(), 3);
    let meta_hits = kalshi::match_series_entries(&catalog, "META", 8);
    assert!(
        meta_hits.is_empty(),
        "META must not false-match KXMETAL: {meta_hits:?}"
    );

    // Catalyst match ranks high-volume KX series ahead of zero-volume legacy series
    let openai_hits = kalshi::match_series_entries(&catalog, "OpenAI", 8);
    assert_eq!(openai_hits.len(), 2);
    assert_eq!(openai_hits[0].ticker, "KXIPOOPENAI");
    assert_eq!(openai_hits[1].ticker, "OAIAGI");

    // yes_sub_title appends distinct label without duplicating already-present thresholds
    let mkts_json = r#"{
      "markets": [
        {
          "ticker": "KXEARNINGSMENTIONORCL-26DEC10-DEBT",
          "event_ticker": "KXEARNINGSMENTIONORCL-26DEC10",
          "title": "What will Oracle say during their next earnings call?",
          "yes_sub_title": "Debt",
          "yes_bid_dollars": "0.78",
          "yes_ask_dollars": "0.79",
          "volume_fp": "521.02"
        },
        {
          "ticker": "KXORCLREV-27Q2-21680M",
          "event_ticker": "KXORCLREV-27Q2",
          "title": "Will Oracle’s total revenue be above $21.68 billion in Q2 2027?",
          "yes_sub_title": "Above $21.68 billion",
          "yes_bid_dollars": "0.06",
          "yes_ask_dollars": "0.07",
          "volume_fp": "1569.37"
        }
      ]
    }"#;
    let mkts = kalshi::parse_kalshi_markets_json(mkts_json, "").unwrap();
    assert_eq!(mkts.len(), 2);
    assert_eq!(
        mkts[0].title,
        "What will Oracle say during their next earnings call? (Debt)"
    );
    assert_eq!(
        mkts[1].title,
        "Will Oracle’s total revenue be above $21.68 billion in Q2 2027?"
    );
}

#[test]
fn parses_notes_loans_xbrl_debt_polymarket_spread_and_market_calendar() {
    // 1. Oracle-style XBRL debt tags (LongTermNotesAndLoans + NotesPayableCurrent)
    let xbrl = r#"{
      "entityName": "ORACLE CORP",
      "facts": {
        "us-gaap": {
          "Revenues": {"units": {"USD": [
            {"start":"2026-06-01","end":"2026-08-31","val":19350000000,"fp":"Q1","form":"10-Q","filed":"2026-09-11"}
          ]}},
          "CashAndCashEquivalentsAtCarryingValue": {"units": {"USD": [
            {"end":"2026-08-31","val":36372000000,"fp":"Q1","form":"10-Q","filed":"2026-09-11"}
          ]}},
          "AvailableForSaleSecuritiesDebtSecuritiesCurrent": {"units": {"USD": [
            {"end":"2026-08-31","val":708000000,"fp":"Q1","form":"10-Q","filed":"2026-09-11"}
          ]}},
          "LongTermNotesAndLoans": {"units": {"USD": [
            {"end":"2026-08-31","val":117712000000,"fp":"Q1","form":"10-Q","filed":"2026-09-11"}
          ]}},
          "NotesPayableCurrent": {"units": {"USD": [
            {"end":"2026-08-31","val":7625000000,"fp":"Q1","form":"10-Q","filed":"2026-09-11"}
          ]}}
        }
      }
    }"#;
    let rows = edgar::parse_xbrl_company_facts_json(xbrl, "ORCL").unwrap();
    let q1 = rows
        .iter()
        .find(|r| r.period_end == "2026-08-31")
        .expect("ORCL Q1 row must exist");
    assert!((q1.total_debt_usd.unwrap() - 125_337_000_000.0).abs() < 1.0);
    assert!((q1.cash_st_inv_usd.unwrap() - 37_080_000_000.0).abs() < 1.0);

    // 2. Polymarket Gamma quote parsing (string-encoded bestBid/bestAsk & spread fallback) + CLOB /spread
    let gamma_str = r#"[{
      "id": "7359100",
      "slug": "will-oracle-get-a-credit-rating-downgrade-before-2028",
      "question": "Will Oracle (ORCL) get a credit rating downgrade before 2028?",
      "clobTokenIds": "[\"67936429041607039227236610257471312695499454372532531744881918326332187803983\"]",
      "outcomePrices": "[\"0.8\", \"0.2\"]",
      "volume": "58678.27",
      "bestBid": "0.77",
      "bestAsk": "0.83"
    }]"#;
    let (tok, prob, vol, spread) =
        polymarket::parse_gamma_market_quote_json(gamma_str, "orcl").unwrap();
    assert!(tok.starts_with("679364"));
    assert!((prob.unwrap() - 0.80).abs() < 1e-6);
    assert!((vol.unwrap() - 58_678.27).abs() < 1e-2);
    assert!((spread.unwrap() - 0.06).abs() < 1e-6);

    let gamma_direct_spread =
        r#"[{"clobTokenIds":"[\"123\"]","volumeNum":25000.0,"spread":"0.04"}]"#;
    let (_, _, vol2, sp2) =
        polymarket::parse_gamma_market_quote_json(gamma_direct_spread, "x").unwrap();
    assert!((vol2.unwrap() - 25_000.0).abs() < 1e-6);
    assert!((sp2.unwrap() - 0.04).abs() < 1e-6);

    assert!(
        (polymarket::parse_clob_spread_json(r#"{"spread":"0.06"}"#).unwrap() - 0.06).abs() < 1e-6
    );
    assert!(polymarket::parse_clob_spread_json(r#"{"spread":"invalid"}"#).is_none());

    // 3. Finnhub symbol-less market-wide earnings calendar parser
    let mkt_cal = r#"{"earningsCalendar":[
      {"symbol":"ORCL","date":"2026-12-14","hour":"","quarter":2,"year":2027,"epsEstimate":1.9338,"epsActual":null,"revenueEstimate":21747851113},
      {"symbol":"ORCL","date":"2027-03-08","hour":"","quarter":3,"year":2027,"epsEstimate":2.0664,"epsActual":null,"revenueEstimate":23817327124},
      {"symbol":"NVDA","date":"2026-11-17","hour":"amc","quarter":3,"year":2027,"epsEstimate":2.52,"epsActual":2.68},
      {"symbol":"NOEST","date":"2026-12-20","quarter":4,"year":2026,"epsEstimate":null,"epsActual":null},
      {"symbol":"BAD:SYM","date":"2026-12-20","quarter":4,"year":2026,"epsEstimate":1.0,"epsActual":null}
    ]}"#;
    let snaps = finnhub::parse_market_earnings_calendar_snapshots(mkt_cal, "2026-12-05").unwrap();
    assert_eq!(snaps.len(), 2);
    assert_eq!(snaps[0].symbol, "ORCL");
    assert_eq!(snaps[0].target_period, "2027Q2");
    assert_eq!(snaps[0].captured_date, "2026-12-05");
    assert!((snaps[0].eps_estimate - 1.9338).abs() < 1e-6);
    assert_eq!(snaps[1].target_period, "2027Q3");
}

#[test]
fn fcf_yield_uses_equity_pfcf_but_never_ev_fcf() {
    let ev_only = r#"{"metric":{"peTTM":15.0,"currentEv/freeCashFlowTTM":10.0}}"#;
    let cache = finnhub::parse_basic_financials_json(ev_only, "TEST")
        .unwrap()
        .unwrap();
    let stats = compute_valuation_stats(None, Some(&cache), &[]);
    assert_eq!(stats.pe_ttm, Some(15.0));
    assert_eq!(stats.fcf_yield_pct, None);

    let equity_pfcf = r#"{"metric":{"peTTM":15.0,"pfcfShareTTM":25.0}}"#;
    let cache = finnhub::parse_basic_financials_json(equity_pfcf, "TEST")
        .unwrap()
        .unwrap();
    let stats = compute_valuation_stats(None, Some(&cache), &[]);
    assert_eq!(stats.fcf_yield_pct, Some(4.0));
}

#[test]
fn finnhub_annual_series_is_limited_to_actual_five_year_window() {
    let today = Utc::now().date_naive();
    let points: Vec<serde_json::Value> = (0..20u32)
        .map(|i| {
            serde_json::json!({
                "period": today.checked_sub_months(Months::new(i * 12 + 1)).unwrap().format("%Y-%m-%d").to_string(),
                "v": 10.0 + f64::from(i)
            })
        })
        .collect();
    let body = serde_json::json!({
        "metric": {"peTTM": 15.0},
        "series": {"annual": {"pe": points}}
    })
    .to_string();

    let cache = finnhub::parse_basic_financials_json(&body, "TEST")
        .unwrap()
        .unwrap();
    let series: finnhub::FinnhubMetricSeries =
        serde_json::from_str(cache.series_json.as_deref().unwrap()).unwrap();
    assert_eq!(series.pe.len(), 5);
}

#[test]
fn macro_cftc_registry_contains_the_twelve_verified_contracts() {
    let codes: Vec<_> = cftc::MACRO_COT_CONTRACTS
        .iter()
        .map(|(code, _)| *code)
        .collect();
    assert_eq!(
        codes,
        vec![
            "13874A", "043602", "088691", "067651", "098662", "097741", "042601", "1170E1",
            "085692", "239742", "209742", "134741",
        ]
    );
    assert_eq!(
        cftc::detailed_report_kind("209742"),
        cftc::CftcDetailedKind::Tff
    );
    assert_eq!(
        cftc::detailed_report_kind("134741"),
        cftc::CftcDetailedKind::Tff
    );
    assert!(fred::MACRO_FRED_SERIES.iter().any(|s| s.id == "CCSA"));
    assert!(fred::MACRO_FRED_SERIES.iter().any(|s| s.id == "VIX3M"));

    let cutoff = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let vix3m_rows = fred::parse_cboe_index_csv(
        "DATE,OPEN,HIGH,LOW,CLOSE\n12/03/2026,21.11,21.24,20.16,20.31\n12/04/2026,21.30,22.69,20.90,22.54\n",
        "VIX3M",
        cutoff,
        100,
    )
    .unwrap();
    assert_eq!(vix3m_rows.len(), 2);
    assert_eq!(vix3m_rows[1].series_id, "VIX3M");
    assert_eq!(vix3m_rows[1].value, 22.54);
}

#[test]
fn fred_parser_skips_missing_and_invalid_values_sorts_and_deduplicates() {
    let body = r#"{"observations":[
        {"date":"2025-02-01","value":"."},
        {"date":"2025-01-08","value":"1.25"},
        {"date":"not-a-date","value":"9"},
        {"date":"2025-01-01","value":"1.0"},
        {"date":"2025-01-08","value":"1.5"},
        {"date":"2025-01-15","value":"NaN"}
    ]}"#;
    let rows = fred::parse_fred_observations_json(body, "T10Y2Y", 42).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].observation_date, "2025-01-01");
    assert_eq!(rows[0].value, 1.0);
    assert_eq!(rows[1].observation_date, "2025-01-08");
    assert_eq!(rows[1].value, 1.5);
    assert!(rows.iter().all(|row| row.series_id == "T10Y2Y"));
    assert!(rows.iter().all(|row| row.fetched_at == 42));
    assert!(fred::parse_fred_observations_json("{}", "T10Y2Y", 42).is_err());
}

#[tokio::test]
async fn fred_missing_api_key_skips_without_an_error() {
    let db = common::db().await;
    let cfg = crowd_vs_cash::config::AppConfig::default();
    let clients = crowd_vs_cash::sources::SourceClients::new(&cfg).unwrap();
    let result = fred::fetch_fred_series(&clients, &db, "T10Y2Y", None, true)
        .await
        .unwrap();
    assert!(result.is_none());
}

#[tokio::test]
async fn fred_mocked_fetch_uses_json_api_and_serves_second_read_from_cache() {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 4096];
        let bytes_read = stream.read(&mut request).unwrap();
        let request = String::from_utf8_lossy(&request[..bytes_read]).into_owned();
        let body = r#"{"observations":[
            {"realtime_start":"2025-01-10","realtime_end":"2025-01-10","date":"2025-01-01","value":"0.25"},
            {"realtime_start":"2025-01-10","realtime_end":"2025-01-10","date":"2025-01-08","value":"0.50"},
            {"realtime_start":"2025-01-10","realtime_end":"2025-01-10","date":"2025-01-09","value":"."}
        ]}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        request
    });

    let db = common::db().await;
    let cfg = crowd_vs_cash::config::AppConfig::default();
    let clients = crowd_vs_cash::sources::SourceClients::new(&cfg).unwrap();
    let base = format!("http://{address}/fred");
    let first = fred::fetch_fred_series_with_base(&clients, &db, &base, "T10Y2Y", "test-key", true)
        .await
        .unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[1].value, 0.50);

    let second =
        fred::fetch_fred_series_with_base(&clients, &db, &base, "T10Y2Y", "test-key", false)
            .await
            .unwrap();
    assert_eq!(second.len(), 2);
    assert!(
        db.cache_get("fred:observations:T10Y2Y:v1", false)
            .await
            .unwrap()
            .is_some()
    );

    let request = server.join().unwrap();
    assert!(request.starts_with("GET /fred/series/observations?"));
    assert!(request.contains("series_id=T10Y2Y"));
    assert!(request.contains("api_key=test-key"));
    assert!(request.contains("file_type=json"));
    assert!(request.contains("observation_start="));
    assert!(request.contains("sort_order=asc"));
}

#[tokio::test]
async fn cached_get_retries_5xx_and_429_then_serves_cached_body() {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for attempt in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request).unwrap();
            let (status, extra_header, body) = match attempt {
                0 => ("500 Internal Server Error", "", "retry"),
                1 => ("429 Too Many Requests", "Retry-After: 0\r\n", "retry"),
                _ => ("200 OK", "", "[]"),
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\n{extra_header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });

    let db = common::db().await;
    let cfg = crowd_vs_cash::config::AppConfig::default();
    let clients = crowd_vs_cash::sources::SourceClients::new(&cfg).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{address}/retry");
    let fetch = |force_refresh| {
        crowd_vs_cash::sources::FetchSpec::new(
            "retry_test",
            "retry:test",
            &url,
            3600,
            force_refresh,
        )
    };
    let (body, cached) = clients
        .cached_get(&db, &client, None, fetch(true), |body| Ok(body.to_string()))
        .await
        .unwrap();
    assert_eq!(body, "[]");
    assert!(!cached);

    let (body, cached) = clients
        .cached_get(
            &db,
            &client,
            None,
            fetch(false),
            |body| Ok(body.to_string()),
        )
        .await
        .unwrap();
    assert_eq!(body, "[]");
    assert!(cached);
    server.join().unwrap();
}

#[tokio::test]
async fn cached_get_rejects_malformed_json_without_persisting_it() {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 2048];
        let _ = stream.read(&mut request).unwrap();
        let body = "{\"truncated\":";
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });

    let db = common::db().await;
    let cfg = crowd_vs_cash::config::AppConfig::default();
    let clients = crowd_vs_cash::sources::SourceClients::new(&cfg).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{address}/broken-json");
    let result = clients
        .cached_get(
            &db,
            &client,
            None,
            crowd_vs_cash::sources::FetchSpec::new("finnhub", "json:broken", &url, 3600, true),
            |body| Ok(body.to_string()),
        )
        .await;
    assert!(result.is_err());
    assert!(db.cache_get("json:broken", true).await.unwrap().is_none());
    let quota_calls: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT call_count FROM api_quota_ledger WHERE source = 'finnhub'",
                [],
                |row| row.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(
        quota_calls, 1,
        "validation failure still consumed an HTTP call"
    );
    server.join().unwrap();
}

#[tokio::test]
async fn cached_get_does_not_persist_endpoint_invalid_json() {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 2048];
        let _ = stream.read(&mut request).unwrap();
        let body = "{\"market\":null}";
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });

    let db = common::db().await;
    let cfg = crowd_vs_cash::config::AppConfig::default();
    let clients = crowd_vs_cash::sources::SourceClients::new(&cfg).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{address}/wrong-shape");
    let result = clients
        .cached_get(
            &db,
            &client,
            None,
            crowd_vs_cash::sources::FetchSpec::new(
                "polymarket",
                "poly:wrong-shape",
                &url,
                3600,
                true,
            ),
            |body| {
                let (token_id, probability, _, _) =
                    polymarket::parse_gamma_market_quote_json(body, "wrong-shape")?;
                if token_id.is_empty() && probability.is_none() {
                    Err(crowd_vs_cash::error::CvcError::InvalidArg(
                        "missing market".into(),
                    ))
                } else {
                    Ok(())
                }
            },
        )
        .await;

    assert!(result.is_err());
    assert!(
        db.cache_get("poly:wrong-shape", true)
            .await
            .unwrap()
            .is_none()
    );
    server.join().unwrap();
}

#[tokio::test]
async fn cached_get_rejects_declared_response_over_size_limit() {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 2048];
        let _ = stream.read(&mut request).unwrap();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            50 * 1024 * 1024 + 1
        )
        .unwrap();
    });

    let db = common::db().await;
    let cfg = crowd_vs_cash::config::AppConfig::default();
    let clients = crowd_vs_cash::sources::SourceClients::new(&cfg).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{address}/too-large");
    let error = clients
        .cached_get(
            &db,
            &client,
            None,
            crowd_vs_cash::sources::FetchSpec::new("size_test", "size:large", &url, 3600, true),
            |body| Ok(body.to_string()),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("byte limit"));
    server.join().unwrap();
}

#[test]
fn rss_items_without_valid_pubdate_are_dropped() {
    let undated = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <item><title>Undated Acme headline</title><link>https://news.test/undated</link></item>
  <item><title>Invalid Acme headline</title><link>https://news.test/invalid</link><pubDate>not-a-date</pubDate></item>
</channel></rss>"#;
    assert!(social::parse_rss_feed(undated, "ACME", "test", "test", 5).is_empty());

    let dated = undated.replace("not-a-date", "Thu, 03 Dec 2026 14:30:00 +0000");
    let items = social::parse_rss_feed(&dated, "ACME", "test", "test", 5);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title_or_text, "Invalid Acme headline");
}

#[test]
fn parses_apewisdom_wiki_audit_and_text_helpers_without_sqlite() {
    let ape_json = r#"{
      "results": [
        {"rank": 1, "ticker": "$nvda", "mentions": "420", "upvotes": 1500, "rank_24h_ago": 3, "mentions_24h_ago": "210"},
        {"rank": 2, "ticker": "", "mentions": 10}
      ]
    }"#;
    let ape_rows = apewisdom::parse_apewisdom_json(ape_json, "2026-12-05", 1_796_428_800).unwrap();
    assert_eq!(ape_rows.len(), 1);
    assert_eq!(ape_rows[0].symbol, "NVDA");
    assert_eq!(ape_rows[0].rank, Some(1));
    assert_eq!(ape_rows[0].mentions_24h, Some(420));

    let wiki_audit_json = r#"{
      "query": {
        "pages": [{
          "categories": [{"title": "Category:Technology companies of the United States"}],
          "revisions": [
            {"timestamp": "2026-12-04T12:00:00Z", "comment": "Q3 earnings beat", "tags": []},
            {"timestamp": "2026-12-04T13:00:00Z", "comment": "vandalism", "tags": ["mw-reverted"]}
          ]
        }]
      }
    }"#;
    let audit =
        wikipedia::parse_wiki_spike_audit_json(wiki_audit_json, "nvda", "Nvidia", 1_796_428_800)
            .unwrap();
    assert_eq!(audit.symbol, "NVDA");
    assert!(!audit.is_non_company_page);
    assert!(audit.has_financial_edits);
    assert_eq!(audit.edits_7d, 1);

    assert_eq!(
        clean_snippet("<b>Hello &amp; world</b> https://example.com/a", 64),
        "Hello & world"
    );
    assert_eq!(
        clean_snippet("Will CPI be < 3% in Q4?", 64),
        "Will CPI be < 3% in Q4?"
    );
    assert_eq!(
        clean_snippet("Will CPI be < 2% or > 4%?", 64),
        "Will CPI be < 2% or > 4%?"
    );
    assert_eq!(
        clean_snippet("<b>CPI &lt; 3%</b> <!-- note --> &lt;3%", 64),
        "CPI < 3% <3%"
    );
    let (norm, tokens) = normalize_headline_tokens(
        "[Reuters] Nvidia shares jump - Reuters",
        Some("nvda"),
        None,
        true,
    );
    assert_eq!(norm, "nvidia jump");
    assert!(tokens.contains("nvidia"));
    assert!(tokens.contains("jump"));
}

#[test]
fn xbrl_10k_frame_overrides_fy_fp_and_polymarket_zero_spread_guard() {
    let xbrl_json = r#"{
      "entityName": "FRAME CO",
      "facts": {
        "us-gaap": {
          "Revenues": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-03-31","val":250000000,"fp":"FY","form":"10-K","frame":"CY2025Q1","filed":"2026-02-15"},
            {"start":"2025-01-01","end":"2025-12-31","val":1200000000,"fp":"FY","form":"10-K","frame":"CY2025","filed":"2026-02-15"}
          ]}},
          "SalesRevenueNet": {"units": {"USD": [
            {"start":"2025-01-02","end":"2025-12-31","val":999000000,"fp":"FY","form":"10-K","frame":"CY2025","filed":"2026-02-15"}
          ]}}
        }
      }
    }"#;
    let rows = edgar::parse_xbrl_company_facts_json(xbrl_json, "FRAM").unwrap();
    let q1 = rows.iter().find(|r| r.period_end == "2025-03-31").unwrap();
    assert_eq!(q1.fiscal_period, "Q1");
    let fy = rows
        .iter()
        .find(|r| r.period_end == "2025-12-31" && r.fiscal_period == "FY")
        .unwrap();
    assert_eq!(fy.revenue_usd, Some(1_200_000_000.0));

    let gamma_zero_book = r#"{
      "clobTokenIds": "[\"tok-yes\", \"tok-no\"]",
      "outcomePrices": "[\"0.55\", \"0.45\"]",
      "bestBid": "0.0",
      "bestAsk": "0.0",
      "volume24hr": "15000"
    }"#;
    let (_tok, prob, _vol, spread) =
        polymarket::parse_gamma_market_quote_json(gamma_zero_book, "zero-book").unwrap();
    assert_eq!(prob, Some(0.55));
    assert_eq!(spread, None);

    let search_zero_book = r#"{"events":[{"slug":"ev","markets":[{
      "id":"m1","question":"Will X happen?","active":true,"closed":false,
      "outcomePrices":"[\"0.55\",\"0.45\"]","bestBid":"0.0","bestAsk":"0.0","spread":"2.5"
    }]}]}"#;
    let cands = polymarket::parse_gamma_search_json(search_zero_book).unwrap();
    assert_eq!(cands[0].signals.bid_ask_spread, None);
}

#[test]
fn xbrl_debt_avoids_current_maturity_double_count_and_picks_majority_currency() {
    let debt_json = r#"{
      "entityName": "DEBT CO",
      "facts": {
        "us-gaap": {
          "Revenues": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":50000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "LongTermDebt": {"units": {"USD": [
            {"end":"2025-12-31","val":100000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "LongTermDebtCurrent": {"units": {"USD": [
            {"end":"2025-12-31","val":10000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "CommercialPaper": {"units": {"USD": [
            {"end":"2025-12-31","val":5000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}}
        }
      }
    }"#;
    let rows = edgar::parse_xbrl_company_facts_json(debt_json, "DEBT").unwrap();
    assert_eq!(rows[0].total_debt_usd, Some(105_000_000_000.0));

    let eur_json = r#"{
      "entityName": "EURO CO",
      "facts": {
        "ifrs-full": {
          "Revenue": {"units": {
            "USD": [
              {"start":"2025-01-01","end":"2025-12-31","val":1100000000,"fp":"FY","form":"20-F","filed":"2026-03-01"}
            ],
            "EUR": [
              {"start":"2025-01-01","end":"2025-12-31","val":1000000000,"fp":"FY","form":"20-F","filed":"2026-03-01"},
              {"start":"2024-01-01","end":"2024-12-31","val":900000000,"fp":"FY","form":"20-F","filed":"2026-03-01"},
              {"start":"2023-01-01","end":"2023-12-31","val":800000000,"fp":"FY","form":"20-F","filed":"2026-03-01"}
            ]
          }},
          "DilutedEarningsLossPerShare": {"units": {
            "USD/shares": [
              {"start":"2025-01-01","end":"2025-12-31","val":2.50,"fp":"FY","form":"20-F","filed":"2026-03-01"}
            ]
          }}
        }
      }
    }"#;
    let eur_rows = edgar::parse_xbrl_company_facts_json(eur_json, "EURO").unwrap();
    assert_eq!(eur_rows[0].currency.as_deref(), Some("EUR"));
    assert_eq!(eur_rows[0].revenue_usd, Some(1_000_000_000.0));
    assert_eq!(eur_rows[0].eps_diluted, None);
}

#[test]
fn xbrl_parser_extracts_preferred_stock_and_minority_interest() {
    let json = r#"{
      "entityName": "MIN CO",
      "facts": {
        "us-gaap": {
          "Revenue": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":600000000,"fp":"FY","form":"10-K","filed":"2026-02-01"}
          ]}},
          "MinorityInterest": {"units": {"USD": [
            {"end":"2025-12-31","val":50000000,"fp":"FY","form":"10-K","filed":"2026-02-01"}
          ]}},
          "PreferredStockValue": {"units": {"USD": [
            {"end":"2025-12-31","val":10000000,"fp":"FY","form":"10-K","filed":"2026-02-01"}
          ]}}
        }
      }
    }"#;
    let rows = edgar::parse_xbrl_company_facts_json(json, "MIN").unwrap();
    assert_eq!(rows[0].minority_interest_usd, Some(50_000_000.0));
    assert_eq!(rows[0].preferred_stock_usd, Some(10_000_000.0));
}

#[test]
fn xbrl_same_period_prefers_the_newest_filing() {
    // The same FY reported twice: the 10-K/A refile must win over the original
    // 10-K (the vintage rule behind the restated_inputs disclosure).
    let json = r#"{
      "entityName": "REST CO",
      "facts": {
        "us-gaap": {
          "Revenue": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":1000000000,"fp":"FY","form":"10-K","filed":"2026-02-01"},
            {"start":"2025-01-01","end":"2025-12-31","val":1100000000,"fp":"FY","form":"10-K/A","filed":"2026-03-01"}
          ]}}
        }
      }
    }"#;
    let rows = edgar::parse_xbrl_company_facts_json(json, "REST").unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].revenue_usd, Some(1_100_000_000.0));
    assert_eq!(rows[0].form, "10-K/A");
    assert_eq!(rows[0].effective_filed_date, "2026-03-01");
    assert_eq!(rows[1].revenue_usd, Some(1_000_000_000.0));
    assert_eq!(rows[1].effective_filed_date, "2026-02-01");
    let canonical = crowd_vs_cash::stats::canonicalize_xbrl_rows(&rows);
    assert_eq!(canonical.len(), 1);
    assert_eq!(canonical[0].revenue_usd, Some(1_100_000_000.0));
}

#[test]
fn xbrl_transition_period_form_10k_t_is_excluded_from_fy_windows() {
    // 10-K/T transition reports cover a short non-annual period; the parser's
    // accepted-forms allowlist must keep them out of FY buckets.
    let json = r#"{
      "entityName": "TRANS CO",
      "facts": {
        "us-gaap": {
          "Revenue": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-03-31","val":500000000,"fp":"FY","form":"10-K/T","filed":"2026-02-01"}
          ]}}
        }
      }
    }"#;
    let rows = edgar::parse_xbrl_company_facts_json(json, "TRANS").unwrap();
    assert!(
        rows.is_empty(),
        "10-K/T transition facts must not enter FY windows: {rows:?}"
    );
}

#[test]
fn fred_and_treasury_scale_divisors_pin_net_liquidity_units() {
    // WALCL/WTREGEN arrive in USD millions and normalize to billions; the RRP
    // series is already billions; Treasury DTS TGA rows are millions -> billions.
    assert_eq!(fred::fred_scale_divisor("WALCL"), 1_000.0);
    assert_eq!(fred::fred_scale_divisor("WTREGEN"), 1_000.0);
    assert_eq!(fred::fred_scale_divisor("RRPONTSYD"), 1.0);
    let tga_json = r#"{"data":[{"record_date":"2026-01-05","account_type":"Treasury General Account (Closing)","close_today_bal":"800,000"}]}"#;
    let tga = crowd_vs_cash::sources::treasury::parse_treasury_tga_json(tga_json, 0).unwrap();
    assert_eq!(tga.len(), 1);
    // $800bn stated in millions (800,000) -> 800.0 USD billions.
    assert!((tga[0].value - 800.0).abs() < 1e-6);
}

#[test]
fn form4_amendment_supersedes_share_count_correction_without_dropping_other_tranches() {
    let make = |acc: &str, line: i64, filed: &str, shares: f64, price: f64, is_amend: bool| {
        crowd_vs_cash::db::repo::InsiderTxRecord {
            accession_no: acc.into(),
            line_idx: line,
            symbol: "ACME".into(),
            filing_date: filed.into(),
            trade_date: "2026-11-10".into(),
            insider_name: "JANE DOE".into(),
            insider_title: "CEO".into(),
            tx_code: "P".into(),
            shares,
            price,
            usd_value: shares * price,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: None,
            rpt_owner_cik: Some("0001234567".into()),
            is_amendment: is_amend,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        }
    };

    // Multi-tranche Form 4: 4/A corrects share count on the $50 tranche while $52 tranche survives.
    let deduped = edgar::dedup_form4_transactions(vec![
        make("acc-orig", 0, "2026-11-11", 10_000.0, 50.0, false),
        make("acc-orig", 1, "2026-11-11", 2_000.0, 52.0, false),
        make("acc-amend", 0, "2026-11-14", 1_000.0, 50.0, true),
    ]);
    assert_eq!(deduped.len(), 2);
    assert!(
        deduped
            .iter()
            .any(|t| t.is_amendment && (t.shares - 1_000.0).abs() < 1e-6)
    );
    assert!(
        deduped
            .iter()
            .any(|t| !t.is_amendment && (t.price - 52.0).abs() < 1e-6)
    );

    // Single-tranche Form 4: 4/A correcting both shares and price supersedes original cleanly.
    let deduped_both = edgar::dedup_form4_transactions(vec![
        make("acc-orig2", 0, "2026-11-11", 10_000.0, 50.0, false),
        make("acc-amend2", 0, "2026-11-14", 1_000.0, 51.0, true),
    ]);
    assert_eq!(deduped_both.len(), 1);
    assert!(deduped_both[0].is_amendment);
}

#[test]
fn joint_indirect_dedup_keeps_distinct_insiders_reporting_identical_lines() {
    use crowd_vs_cash::db::repo::InsiderTxRecord;
    let mk = |acc: &str, cik: &str, name: &str| InsiderTxRecord {
        accession_no: acc.into(),
        line_idx: 0,
        symbol: "NOIZ".into(),
        filing_date: "2026-11-14".into(),
        trade_date: "2026-11-10".into(),
        insider_name: name.into(),
        insider_title: "Chief Executive Officer".into(),
        tx_code: "S".into(),
        shares: 10_000.0,
        price: 50.0,
        usd_value: 500_000.0,
        is_10b5_1: false,
        is_corporate_insider: true,
        is_ten_pct_owner: false,
        ownership_type: "I".into(),
        nature_of_ownership: Some("Family Trust".into()),
        post_tx_shares: Some(100_000.0),
        rpt_owner_cik: Some(cik.into()),
        is_amendment: false,
        pre_tx_shares: Some(110_000.0),
        is_plan_flagged: false,
        is_footnote_10b5_1: false,
        is_tax_withholding: false,
        ..Default::default()
    };
    // Two different co-trustees sell the same-size indirect line from an
    // identically-named trust on the same day: both lines must survive.
    let deduped = edgar::dedup_form4_transactions(vec![
        mk("acc-a", "0001111111", "JANE DOE"),
        mk("acc-b", "0002222222", "JOHN ROE"),
    ]);
    assert_eq!(
        deduped.len(),
        2,
        "distinct owners must not collapse into one joint-filing line"
    );
    // The genuine joint-filing case (the same owner re-reported under another
    // accession) still collapses.
    let joint = edgar::dedup_form4_transactions(vec![
        mk("acc-a", "0001111111", "JANE DOE"),
        mk("acc-b", "0001111111", "JANE DOE"),
    ]);
    assert_eq!(joint.len(), 1);
}

#[test]
fn rss_parser_ignores_namespaced_and_nested_tags_inside_item() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/" xmlns:atom="http://www.w3.org/2005/Atom">
  <channel>
    <item>
      <title>Acme posts Q4 results</title>
      <link>https://news.example/acme-q4</link>
      <pubDate>Fri, 04 Dec 2026 12:00:00 GMT</pubDate>
      <media:title>Ignored media caption</media:title>
      <atom:link>https://ignored.example/atom</atom:link>
      <media:content><title>Ignored nested title</title></media:content>
    </item>
  </channel>
</rss>"#;
    let items = crowd_vs_cash::sources::social::parse_rss_feed(xml, "ACME", "yahoo", "yahoo", 10);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title_or_text, "Acme posts Q4 results");
    assert_eq!(
        items[0].url.as_deref(),
        Some("https://news.example/acme-q4")
    );
}

#[test]
fn wtregen_and_walcl_normalize_from_millions_to_billions() {
    let tga_json = r#"{"observations":[
        {"date":"2026-10-28","value":"910500.0"},
        {"date":"2026-11-25","value":"962700.0"}
    ]}"#;
    let tga_rows = fred::parse_fred_observations_json(tga_json, "WTREGEN", 100).unwrap();
    assert_eq!(tga_rows.len(), 2);
    assert!((tga_rows[0].value - 910.5).abs() < 1e-6);
    assert!((tga_rows[1].value - 962.7).abs() < 1e-6);

    let spec = fred::MACRO_FRED_SERIES
        .iter()
        .find(|s| s.id == "WTREGEN")
        .unwrap();
    let summary = crowd_vs_cash::service::summarize_fred_series(spec, &tga_rows).unwrap();
    assert!((summary.latest_value - 962.7).abs() < 1e-6);
    assert!((summary.change_4w.unwrap() - 52.2).abs() < 1e-6);

    let walcl_json = r#"{"observations":[{"date":"2026-11-25","value":"6812400.0"}]}"#;
    let walcl_rows = fred::parse_fred_observations_json(walcl_json, "WALCL", 100).unwrap();
    assert!((walcl_rows[0].value - 6812.4).abs() < 1e-6);

    // RRPONTSYD is already reported in billions and must stay unscaled.
    let rrp_json = r#"{"observations":[{"date":"2026-11-25","value":"180.5"}]}"#;
    let rrp_rows = fred::parse_fred_observations_json(rrp_json, "RRPONTSYD", 100).unwrap();
    assert!((rrp_rows[0].value - 180.5).abs() < 1e-6);
}

#[test]
fn deduplicate_macro_headlines_collapses_syndicated_wires_and_keeps_primary_earliest() {
    use crowd_vs_cash::db::repo::TextEvidenceRecord;
    use crowd_vs_cash::sources::deduplicate_macro_headlines;

    let make = |id: &str, ts: i64, title: &str| TextEvidenceRecord {
        id: id.into(),
        symbol: "__MACRO__".into(),
        source: "google_news".into(),
        published_at: ts,
        title_or_text: title.into(),
        url: None,
    };

    let deduped = deduplicate_macro_headlines(vec![
        make(
            "local1",
            1_700_000_200,
            "Federal Reserve holds benchmark interest rates steady amid sticky inflation - Local News 7",
        ),
        make(
            "wire1",
            1_700_000_050,
            "Federal Reserve holds benchmark interest rates steady amid sticky inflation - Reuters",
        ),
        make(
            "local2",
            1_700_000_300,
            "UPDATE 1-Federal Reserve holds benchmark interest rates steady amid sticky inflation - Daily Herald",
        ),
        make(
            "distinct",
            1_700_000_400,
            "US initial jobless claims drop unexpectedly to six-month low - Bloomberg",
        ),
    ]);

    assert_eq!(deduped.len(), 2);
    assert_eq!(deduped[0].id, "distinct");
    assert_eq!(deduped[1].id, "wire1", "must retain primary wire source");
}

#[test]
fn macro_market_filter_drops_low_volume_and_distant_expiry_contracts() {
    use crowd_vs_cash::sources::polymarket::{
        MarketSignals, PredictionMarketCandidate, is_high_signal_macro_market,
    };

    let now_ts = chrono::DateTime::parse_from_rfc3339("2026-12-06T00:00:00Z")
        .unwrap()
        .timestamp();
    let base = PredictionMarketCandidate {
        venue: "polymarket".into(),
        external_id: "m1".into(),
        title: "US recession in 2027?".into(),
        yes_prob: Some(0.28),
        volume_usd: Some(50_000.0),
        end_date: Some("2027-12-31T00:00:00Z".into()),
        url: None,
        matched_query: Some("Recession".into()),
        signals: MarketSignals::default(),
        sibling_count: 0,
    };
    assert!(is_high_signal_macro_market(&base, now_ts));

    let low_vol = PredictionMarketCandidate {
        volume_usd: Some(2_500.0),
        ..base.clone()
    };
    assert!(!is_high_signal_macro_market(&low_vol, now_ts));

    let far_expiry = PredictionMarketCandidate {
        end_date: Some("2029-12-31T00:00:00Z".into()),
        ..base.clone()
    };
    assert!(!is_high_signal_macro_market(&far_expiry, now_ts));

    let expired = PredictionMarketCandidate {
        end_date: Some("2026-11-01T00:00:00Z".into()),
        ..base
    };
    assert!(!is_high_signal_macro_market(&expired, now_ts));
}

#[test]
fn macro_market_filter_enforces_strict_us_only_scope() {
    use crowd_vs_cash::sources::polymarket::{
        MarketSignals, PredictionMarketCandidate, is_high_signal_macro_market, is_us_macro_market,
        macro_category_matches,
    };

    let now_ts = chrono::DateTime::parse_from_rfc3339("2026-12-06T00:00:00Z")
        .unwrap()
        .timestamp();
    let mk = |venue: &str, ext: &str, title: &str, url: Option<&str>| PredictionMarketCandidate {
        venue: venue.into(),
        external_id: ext.into(),
        title: title.into(),
        yes_prob: Some(0.30),
        volume_usd: Some(75_000.0),
        end_date: Some("2027-06-30T00:00:00Z".into()),
        url: url.map(String::from),
        matched_query: None,
        signals: MarketSignals::default(),
        sibling_count: 0,
    };

    // Foreign / global macro contracts must be rejected across all categories.
    let foreign_cases = [
        (
            "Inflation",
            mk(
                "polymarket",
                "will-south-african-inflation-be-greater-than-5pt0-in-2026",
                "Will South African inflation be greater than 5.0% in 2026?",
                Some("https://polymarket.com/event/south-africa-annual-inflation-2026"),
            ),
        ),
        (
            "Inflation",
            mk(
                "polymarket",
                "will-chinas-cpi-increase",
                "Will China’s CPI increase by 0.4% in November 2026?",
                None,
            ),
        ),
        (
            "Inflation",
            mk(
                "polymarket",
                "will-japans-core-cpi-increase",
                "Will Japan's core CPI increase by less than or equal to 1.9% in 2026?",
                None,
            ),
        ),
        (
            "Inflation",
            mk(
                "polymarket",
                "will-the-uks-2026-inflation",
                "Will the UK’s 2026 inflation be less than 1.0%?",
                None,
            ),
        ),
        (
            "Inflation",
            mk(
                "polymarket",
                "will-brazils-annual-inflation",
                "Will Brazil’s Annual Inflation in 2026 be less than 3.00%?",
                None,
            ),
        ),
        (
            "Inflation",
            mk(
                "polymarket",
                "unlisted-country-inflation",
                "Will Wakanda annual inflation exceed 5.0% in 2026?",
                None,
            ),
        ),
        (
            "Rates",
            mk(
                "polymarket",
                "ecb-rate-cut-dec-2026",
                "Will the ECB cut interest rates in December 2026?",
                None,
            ),
        ),
        (
            "Recession",
            mk(
                "polymarket",
                "uk-recession-in-2026",
                "UK Recession in 2026?",
                None,
            ),
        ),
        (
            "Recession",
            mk(
                "kalshi",
                "KXIMFRECESS-27",
                "Will the IMF declare a global recession before 2027?",
                None,
            ),
        ),
        (
            "Recession",
            mk(
                "kalshi",
                "KXCANRECESSION-27",
                "Will there be a recession in 2027?",
                None,
            ),
        ),
        (
            "Labor & Growth",
            mk(
                "kalshi",
                "KXEZGDPQOQF-26Q4",
                "Will real GDP increase by more than 1.0% in Q4 2026?",
                None,
            ),
        ),
        (
            "Labor & Growth",
            mk(
                "kalshi",
                "CHINAUSGDP-30",
                "Will China overtake US GDP by 2030?",
                None,
            ),
        ),
    ];

    for (cat, item) in foreign_cases {
        assert!(
            !is_us_macro_market(&item),
            "expected foreign market to be rejected: {}",
            item.title
        );
        assert!(!is_high_signal_macro_market(&item, now_ts));
        assert!(!macro_category_matches(&item, cat));
    }

    // Legitimate US contracts on Polymarket and Kalshi must pass.
    let us_cases = [
        (
            "Rates",
            mk(
                "polymarket",
                "fed-dec-2026",
                "Will there be no change in Fed interest rates after the December 2026 meeting?",
                None,
            ),
        ),
        (
            "Recession",
            mk(
                "kalshi",
                "KXRECSSNBER-27",
                "Will there be a recession in 2027?",
                None,
            ),
        ),
        (
            "Inflation",
            mk(
                "kalshi",
                "KXCPI-26NOV-T0.1",
                "Will CPI rise more than 0.1% in November 2026?",
                None,
            ),
        ),
        (
            "Inflation",
            mk(
                "polymarket",
                "will-annual-inflation-be-3pt5-in-november",
                "Will annual inflation be 3.5% in November?",
                Some("https://polymarket.com/event/november-inflation-us-annual"),
            ),
        ),
        (
            "Inflation",
            mk(
                "polymarket",
                "will-november-2026-core-cpi-mom-be-0pt2",
                "Will November 2026 Core CPI MoM be 0.2%?",
                Some("https://polymarket.com/event/core-cpi-mom-november-2026"),
            ),
        ),
        (
            "Labor & Growth",
            mk(
                "kalshi",
                "KXGDP-26Q4-T3.5",
                "Will **real GDP** increase by more than 3.5% in Q4 2026?",
                None,
            ),
        ),
        (
            "Labor & Growth",
            mk(
                "polymarket",
                "will-us-unemployment-reach-5pt5",
                "Will US unemployment reach at least 5.5% in 2026?",
                None,
            ),
        ),
    ];

    for (cat, item) in us_cases {
        assert!(
            is_us_macro_market(&item),
            "expected US market to pass: {}",
            item.title
        );
        assert!(is_high_signal_macro_market(&item, now_ts));
        assert!(macro_category_matches(&item, cat));
    }
}

#[test]
fn parses_cboe_vix_csv_and_preserves_fred_observation_dates() {
    use chrono::NaiveDate;
    use crowd_vs_cash::service::summarize_fred_series;

    let csv = "\
DATE,OPEN,HIGH,LOW,CLOSE
01/02/1990,17.24,17.24,17.24,17.24
12/03/2026,18.610000,21.870000,18.060000,18.460000
12/04/2026,21.490000,22.420000,18.980000,21.670000
";
    let cutoff = NaiveDate::from_ymd_opt(2025, 11, 1).unwrap();
    let vix_rows = fred::parse_cboe_index_csv(csv, "VIXCLS", cutoff, 1_796_568_000).unwrap();
    assert_eq!(vix_rows.len(), 2);
    assert_eq!(vix_rows[0].series_id, "VIXCLS");
    assert_eq!(vix_rows[0].observation_date, "2026-12-03");
    assert_eq!(vix_rows[1].observation_date, "2026-12-04");
    assert!((vix_rows[1].value - 21.67).abs() < 1e-6);

    // FRED observation_date must come from API `date`, never `fetched_at` or `realtime_start`.
    let fred_json = r#"{
        "observations": [
            {"realtime_start": "2026-12-06", "realtime_end": "2026-12-06", "date": "2026-12-02", "value": "3.48"}
        ]
    }"#;
    let fetched_on_dec_6 = chrono::DateTime::parse_from_rfc3339("2026-12-06T15:00:00Z")
        .unwrap()
        .timestamp();
    let hy_rows =
        fred::parse_fred_observations_json(fred_json, "BAMLH0A0HYM2", fetched_on_dec_6).unwrap();
    let hy_spec = fred::MACRO_FRED_SERIES
        .iter()
        .find(|s| s.id == "BAMLH0A0HYM2")
        .unwrap();
    let summary = summarize_fred_series(hy_spec, &hy_rows).unwrap();
    assert_eq!(summary.observation_date, "2026-12-02");
    assert!((summary.latest_value - 3.48).abs() < 1e-6);
}

#[test]
fn parses_cftc_tff_and_disaggregated_and_merges_with_legacy() {
    let tff_json = r#"[
      {
        "cftc_contract_market_code":"13874A",
        "contract_market_name":"E-MINI S&P 500",
        "report_date_as_yyyy_mm_dd":"2026-11-24T00:00:00.000",
        "open_interest_all":"2000000",
        "lev_money_positions_long":"500000",
        "lev_money_positions_short":"200000",
        "asset_mgr_positions_long":"400000",
        "asset_mgr_positions_short":"600000"
      }
    ]"#;
    let tff = cftc::parse_cftc_tff_json(tff_json).unwrap();
    assert_eq!(tff.len(), 1);
    assert_eq!(tff[0].report_type.as_deref(), Some("tff"));
    assert_eq!(tff[0].fast_money_net, Some(300_000.0));
    assert_eq!(tff[0].slow_money_net, Some(-200_000.0));

    let disagg_json = r#"[
      {
        "cftc_contract_market_code":"085692",
        "contract_market_name":"COPPER",
        "report_date_as_yyyy_mm_dd":"2026-11-24T00:00:00.000",
        "open_interest_all":"250000",
        "m_money_positions_long_all":"40000",
        "m_money_positions_short_all":"80000",
        "prod_merc_positions_long":"90000",
        "prod_merc_positions_short":"45000"
      }
    ]"#;
    let disagg = cftc::parse_cftc_disaggregated_json(disagg_json).unwrap();
    assert_eq!(disagg.len(), 1);
    assert_eq!(disagg[0].report_type.as_deref(), Some("disaggregated"));
    assert_eq!(disagg[0].fast_money_net, Some(-40_000.0));
    assert_eq!(disagg[0].slow_money_net, Some(45_000.0));

    let legacy_json = r#"[
      {
        "cftc_contract_market_code":"13874A",
        "contract_market_name":"E-MINI S&P 500",
        "report_date_as_yyyy_mm_dd":"2026-11-24T00:00:00.000",
        "open_interest_all":"2000000",
        "noncomm_positions_long_all":"600000",
        "noncomm_positions_short_all":"450000"
      }
    ]"#;
    let legacy = cftc::parse_cftc_cot_json(legacy_json).unwrap();
    let merged = cftc::merge_legacy_and_detailed_cot(legacy, tff);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].noncomm_net, 150_000.0);
    assert_eq!(merged[0].fast_money_net, Some(300_000.0));
    assert_eq!(merged[0].slow_money_net, Some(-200_000.0));

    let st = compute_cftc_cot_stats(&merged, "13874A", "E-MINI S&P 500");
    assert_eq!(st.fast_money_label.as_deref(), Some("Leveraged Money"));
    assert_eq!(st.slow_money_label.as_deref(), Some("Asset Managers"));
    assert_eq!(st.fast_money_net_pct_oi, Some(15.0));
    assert_eq!(st.slow_money_net_pct_oi, Some(-10.0));
    assert_eq!(st.fast_vs_slow_divergence_pp, Some(25.0));
}

#[test]
fn cftc_detailed_only_rows_do_not_become_legacy_positioning() {
    let detailed = CftcCotRecord {
        contract_code: "NQ".into(),
        report_date: "2026-12-01".into(),
        market_name: "NASDAQ 100".into(),
        open_interest: 1_000.0,
        noncomm_long: 300.0,
        noncomm_short: 100.0,
        noncomm_net: 200.0,
        report_type: Some("tff".into()),
        fast_money_net: Some(200.0),
        ..Default::default()
    };

    let merged = cftc::merge_legacy_and_detailed_cot(vec![], vec![detailed]);
    assert!(merged.is_empty());
    let stats = compute_cftc_cot_stats(&merged, "NQ", "NASDAQ 100");
    assert_eq!(stats.noncomm_net_contracts, None);
    assert_eq!(stats.fast_money_net_contracts, None);
}

#[test]
fn parses_treasury_fiscal_data_tga_debt_and_fred_release_dates() {
    use crowd_vs_cash::sources::treasury;

    let tga_body = r#"{"data":[
        {"record_date":"2026-12-04","account_type":"Treasury General Account (TGA) Opening Balance","open_today_bal":"840000","close_today_bal":"null"},
        {"record_date":"2026-12-04","account_type":"Treasury General Account (TGA) Closing Balance","open_today_bal":"852300","close_today_bal":"null"},
        {"record_date":"2026-12-03","account_type":"Treasury General Account (TGA) Closing Balance","open_today_bal":"839100","close_today_bal":"null"}
    ]}"#;
    let tga = treasury::parse_treasury_tga_json(tga_body, 1).unwrap();
    assert_eq!(tga.len(), 2);
    assert_eq!(tga[1].observation_date, "2026-12-04");
    assert!((tga[1].value - 852.3).abs() < 1e-6);

    let debt_body = r#"{"data":[
        {"record_date":"2026-12-04","tot_pub_debt_out_amt":"36250000000000.00"}
    ]}"#;
    let debt = treasury::parse_treasury_debt_json(debt_body, 1).unwrap();
    assert_eq!(debt.len(), 1);
    assert!((debt[0].value - 36.25).abs() < 1e-6);

    let release_body = r#"{"release_dates":[
        {"release_id":10,"date":"2026-12-10"},
        {"release_id":10,"date":"2026-11-13"}
    ]}"#;
    let dates = fred::parse_fred_release_dates_json(release_body).unwrap();
    assert_eq!(dates.len(), 2);
    assert_eq!(dates[0].to_string(), "2026-11-13");
    assert_eq!(dates[1].to_string(), "2026-12-10");
}

#[test]
fn xbrl_includes_debt_securities_current_and_derives_q4_diluted_eps() {
    let body = r#"{
      "facts": {
        "us-gaap": {
          "Revenues": {
            "units": {
              "USD": [
                {"start":"2025-09-28","end":"2026-06-27","val":364357000000,"fp":"Q3","form":"10-Q","filed":"2026-07-31"},
                {"start":"2025-09-28","end":"2026-09-26","val":478834000000,"fp":"FY","form":"10-K","filed":"2026-11-03"}
              ]
            }
          },
          "EarningsPerShareDiluted": {
            "units": {
              "USD/shares": [
                {"start":"2025-09-28","end":"2026-06-27","val":6.88,"fp":"Q3","form":"10-Q","filed":"2026-07-31"},
                {"start":"2026-03-29","end":"2026-06-27","val":2.02,"fp":"Q3","form":"10-Q","filed":"2026-07-31"},
                {"start":"2025-09-28","end":"2026-09-26","val":8.98,"fp":"FY","form":"10-K","filed":"2026-11-03"}
              ]
            }
          },
          "CashAndCashEquivalentsAtCarryingValue": {
            "units": {
              "USD": [
                {"end":"2026-09-26","val":22443000000,"form":"10-K","filed":"2026-11-03"}
              ]
            }
          },
          "DebtSecuritiesCurrent": {
            "units": {
              "USD": [
                {"end":"2026-09-26","val":34143000000,"form":"10-K","filed":"2026-11-03"}
              ]
            }
          },
          "LongTermDebtNoncurrent": {
            "units": {
              "USD": [
                {"end":"2026-09-26","val":32366000000,"form":"10-K","filed":"2026-11-03"}
              ]
            }
          },
          "DebtCurrent": {
            "units": {
              "USD": [
                {"end":"2026-09-26","val":1000000000,"form":"10-K","filed":"2026-11-03"}
              ]
            }
          }
        }
      }
    }"#;

    let rows = edgar::parse_xbrl_company_facts_json(body, "NVDA").unwrap();
    let q4 = rows
        .iter()
        .find(|r| r.fiscal_period == "Q4" && r.period_end == "2026-09-26")
        .expect("derived Q4 row should exist");
    assert_eq!(q4.revenue_usd, Some(114_477_000_000.0));
    // Diluted EPS is non-additive across weighted-share periods; never fabricated via FY - 9M.
    assert_eq!(q4.eps_diluted, None);
    let fy = rows
        .iter()
        .find(|r| r.fiscal_period == "FY" && r.period_end == "2026-09-26")
        .expect("FY row should exist");
    assert_eq!(fy.eps_diluted, Some(8.98));
    assert_eq!(q4.cash_st_inv_usd, Some(56_586_000_000.0));
    assert_eq!(q4.total_debt_usd, Some(33_366_000_000.0));

    let q3 = rows
        .iter()
        .find(|r| r.fiscal_period == "Q3" && r.period_end == "2026-06-27")
        .expect("standalone Q3 row should exist");
    assert_eq!(q3.eps_diluted, Some(2.02));
}

#[test]
fn material_filings_include_late_filing_notices_and_amendments() {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let body = format!(
        r#"{{
      "filings": {{
        "recent": {{
          "accessionNumber": ["0001045810-26-000095", "0001045810-26-000094", "0001045810-26-000093"],
          "filingDate": ["{today}", "{today}", "{today}"],
          "form": ["NT 10-Q", "10-Q/A", "4"],
          "primaryDocument": ["nt10q.htm", "q3a.htm", "form4.xml"],
          "items": [[], [], []],
          "primaryDocDescription": ["NT 10-Q", "10-Q/A", "FORM 4"]
        }}
      }}
    }}"#
    );
    let filings = edgar::parse_submissions_material_filings(&body, "NVDA", 1045810).unwrap();
    assert_eq!(filings.len(), 2);
    assert_eq!(
        filings[0].title_or_text,
        "NT 10-Q: Notification of Late Quarterly Filing"
    );
    assert_eq!(
        filings[1].title_or_text,
        "10-Q/A: Amended Quarterly Financial Report"
    );
}

#[test]
fn finnhub_series_prefers_quarterly_pe_ttm_and_ev_ebitda_ttm_over_annual() {
    let body = r#"{
      "metric": {
        "peTTM": 14.89,
        "evEbitdaTTM": 21.48,
        "pbQuarterly": 6.18
      },
      "series": {
        "quarterly": {
          "peTTM": [
            {"period": "2026-09-30", "v": 17.78},
            {"period": "2026-06-30", "v": 17.73},
            {"period": "2026-03-31", "v": 21.69},
            {"period": "2025-12-31", "v": 28.61},
            {"period": "2025-09-30", "v": 24.50},
            {"period": "2025-06-30", "v": 23.10}
          ],
          "evEbitdaTTM": [
            {"period": "2026-09-30", "v": 25.57},
            {"period": "2026-06-30", "v": 29.27},
            {"period": "2026-03-31", "v": 25.03},
            {"period": "2025-12-31", "v": 22.10},
            {"period": "2025-09-30", "v": 19.80},
            {"period": "2025-06-30", "v": 18.90}
          ]
        },
        "annual": {
          "pe": [
            {"period": "2025-12-31", "v": 28.61},
            {"period": "2024-12-31", "v": 23.21}
          ],
          "evEbitda": [
            {"period": "2025-12-31", "v": 22.10},
            {"period": "2024-12-31", "v": 18.14}
          ]
        }
      }
    }"#;
    let rec = finnhub::parse_basic_financials_json(body, "GOOG")
        .unwrap()
        .expect("should parse valuation record");
    let series: finnhub::FinnhubMetricSeries =
        serde_json::from_str(rec.series_json.as_deref().unwrap()).unwrap();
    assert_eq!(
        series.pe.len(),
        6,
        "should pick quarterly peTTM over annual pe"
    );
    assert_eq!(series.pe[0].0, "2026-09-30");
    assert_eq!(
        series.ev_ebitda.len(),
        6,
        "should pick quarterly evEbitdaTTM over annual evEbitda"
    );
    assert_eq!(series.ev_ebitda[0].0, "2026-09-30");
}

#[test]
fn wikipedia_corporate_slug_selection_avoids_common_nouns_and_repairs_stale_slugs() {
    let apple_resp = r#"{
      "query": {
        "pages": [
          {"title": "Apple", "description": "Edible fruit"},
          {"title": "Apple Inc.", "description": "American multinational technology company"}
        ]
      }
    }"#;
    assert_eq!(
        wikipedia::parse_corporate_wiki_slug_json(apple_resp).unwrap(),
        Some("Apple_Inc.".to_string())
    );
    assert_eq!(
        wikipedia::detect_non_corporate_slug_repair(apple_resp, "Apple").unwrap(),
        Some("Apple_Inc.".to_string())
    );

    let alphabet_resp = r#"{
      "query": {
        "pages": [
          {"title": "Alphabet", "description": "Set of letters used to write a given language"},
          {"title": "Alphabet Inc.", "description": "American international technology conglomerate"}
        ]
      }
    }"#;
    assert_eq!(
        wikipedia::detect_non_corporate_slug_repair(alphabet_resp, "Alphabet").unwrap(),
        Some("Alphabet_Inc.".to_string())
    );

    // Already-corporate canonical pages (e.g. Nvidia) must not be altered.
    let nvidia_resp = r#"{
      "query": {
        "pages": [
          {"title": "Nvidia", "description": "American multinational technology company"}
        ]
      }
    }"#;
    assert_eq!(
        wikipedia::parse_corporate_wiki_slug_json(nvidia_resp).unwrap(),
        Some("Nvidia".to_string())
    );
    assert_eq!(
        wikipedia::detect_non_corporate_slug_repair(nvidia_resp, "Nvidia").unwrap(),
        None
    );
}

#[test]
fn headline_relevance_filter_drops_off_topic_rss_and_handles_brands_and_short_tickers() {
    use crowd_vs_cash::sources::headline_matches_ticker;

    // Brand aliases for Alphabet (GOOG)
    assert!(headline_matches_ticker(
        "Constellation's Google Deal Is Large",
        "GOOG",
        Some("Alphabet")
    ));
    assert!(headline_matches_ticker(
        "GOOG Stock $281.75: YouTube Ad Sales Talks Before Fed Week - FinanceFeeds",
        "GOOG",
        Some("Alphabet")
    ));
    assert!(!headline_matches_ticker(
        "Jeff Bezos Sold Amazon Stock on the Day of Its 2026 High",
        "GOOG",
        Some("Alphabet")
    ));
    assert!(!headline_matches_ticker(
        "Why One Wall Street Analyst Sees 60% Upside in Broadcom",
        "GOOG",
        Some("Alphabet")
    ));

    // Short / common-word tickers must not match lowercase English words
    assert!(!headline_matches_ticker(
        "Markets rally on strong jobs data",
        "ON",
        Some("ON Semiconductor")
    ));
    assert!(headline_matches_ticker(
        "ON beats quarterly estimates on auto chip demand",
        "ON",
        Some("ON Semiconductor")
    ));
    assert!(!headline_matches_ticker(
        "I'm 45 and tired of stock market volatility - Yahoo",
        "NVDA",
        Some("Nvidia")
    ));

    // Filtered RSS drops off-topic entries BEFORE enforcing limit
    let rss = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <item>
    <title>Jeff Bezos Sold Amazon Stock</title>
    <link>https://example.com/1</link>
    <pubDate>Sun, 06 Dec 2026 12:00:00 GMT</pubDate>
  </item>
  <item>
    <title>Musk Wants a Cybercab Every 5 Seconds</title>
    <link>https://example.com/2</link>
    <pubDate>Sun, 06 Dec 2026 11:00:00 GMT</pubDate>
  </item>
  <item>
    <title>Anthropic vs. Alphabet: Better AI Stock?</title>
    <link>https://example.com/3</link>
    <pubDate>Sun, 06 Dec 2026 10:00:00 GMT</pubDate>
  </item>
</channel></rss>"#;
    let kept =
        social::parse_rss_feed_filtered(rss, "GOOG", "yahoo", "yahoo_rss", Some("Alphabet"), 1);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].title_or_text.contains("Alphabet"));
}

#[test]
fn audit_xbrl_prevents_quarter_splitting_cross_concept_clobber_and_subconcept_shadowing() {
    let json = r#"{
      "facts": {
        "us-gaap": {
          "Revenues": {
            "units": {
              "USD": [
                {"start": "2024-01-01", "end": "2024-03-31", "val": 1000000000, "form": "10-Q", "fp": "Q1", "filed": "2024-05-01", "accn": "0001-24-0001", "frame": "CY2024Q1"},
                {"start": "2024-01-01", "end": "2024-03-31", "val": 1050000000, "form": "10-K", "fp": "FY", "filed": "2025-02-20", "accn": "0001-25-0001"},
                {"start": "2024-01-01", "end": "2024-03-31", "val": 1060000000, "form": "10-K/A", "fp": "FY", "filed": "2025-02-20", "accn": "0001-25-0002"}
              ]
            }
          },
          "RevenueFromContractWithCustomerExcludingAssessedTax": {
            "units": {
              "USD": [
                {"start": "2024-01-01", "end": "2024-03-31", "val": 400000000, "form": "10-Q", "fp": "Q1", "filed": "2024-05-01", "accn": "0001-24-0001"}
              ]
            }
          },
          "NetCashProvidedByUsedInOperatingActivities": {
            "units": {
              "USD": [
                {"start": "2024-01-01", "end": "2024-03-31", "val": 250000000, "form": "10-Q", "fp": "Q1", "filed": "2024-05-01", "accn": "0001-24-0001", "frame": "CY2024Q1"}
              ]
            }
          },
          "LongTermDebtNoncurrent": {
            "units": {
              "USD": [
                {"end": "2024-03-31", "val": 15000000000, "form": "10-K", "filed": "2025-02-15", "accn": "0001-25-0001"}
              ]
            }
          },
          "SeniorNotes": {
            "units": {
              "USD": [
                {"end": "2024-03-31", "val": 4000000000, "form": "10-Q", "filed": "2025-05-01", "accn": "0001-25-0003"}
              ]
            }
          },
          "IntangibleAssetsNetExcludingGoodwill": {
            "units": {
              "USD": [
                {"end": "2024-03-31", "val": 50000000000, "form": "10-Q", "filed": "2024-05-01", "accn": "0001-24-0001"}
              ]
            }
          },
          "FiniteLivedIntangibleAssetsNet": {
            "units": {
              "USD": [
                {"end": "2024-03-31", "val": 5000000000, "form": "10-Q", "filed": "2024-05-01", "accn": "0001-24-0001"}
              ]
            }
          },
          "PaymentsToAcquireBusinessesNetOfCashAcquired": {
            "units": {
              "USD": [
                {"start": "2024-01-01", "end": "2024-03-31", "val": -100000000, "form": "10-Q", "fp": "Q1", "filed": "2024-05-01", "accn": "0001-24-0001"}
              ]
            }
          },
          "PaymentsToAcquireBusinessesGross": {
            "units": {
              "USD": [
                {"start": "2024-01-01", "end": "2024-03-31", "val": 200000000, "form": "10-Q", "fp": "Q1", "filed": "2024-05-01", "accn": "0001-24-0001"}
              ]
            }
          },
          "OperatingLeaseLiabilityNoncurrent": {
            "units": {
              "USD": [
                {"end": "2024-03-31", "val": 1200000000, "form": "10-Q", "filed": "2024-05-01", "accn": "0001-24-0001"}
              ]
            }
          },
          "OperatingLeaseLiabilityCurrent": {
            "units": {
              "USD": [
                {"end": "2024-03-31", "val": 300000000, "form": "10-Q", "filed": "2024-05-01", "accn": "0001-24-0001"}
              ]
            }
          }
        }
      }
    }"#;

    let rows = edgar::parse_xbrl_company_facts_json(json, "TEST").unwrap();
    let q_rows: Vec<_> = rows
        .iter()
        .filter(|r| r.period_end == "2024-03-31" && r.fiscal_period != "FY")
        .collect();
    assert!(
        q_rows.iter().all(|r| r.fiscal_period == "Q1"),
        "10-K footnote 3M fact must not split 2024-03-31 into duplicate Q1/Q4 rows: {q_rows:#?}"
    );
    let canonical_q = crowd_vs_cash::stats::canonicalize_xbrl_rows(&rows);
    assert_eq!(
        canonical_q
            .iter()
            .filter(|r| r.period_end == "2024-03-31" && r.fiscal_period != "FY")
            .count(),
        1
    );
    let q = q_rows[0];
    assert_eq!(
        q.revenue_usd,
        Some(1_060_000_000.0),
        "same-day 10-K/A on primary Revenues must win"
    );
    assert_eq!(q.ocf_usd, Some(250_000_000.0));
    assert_eq!(
        q.form, "10-K/A",
        "same-day 10-K/A form must not be clobbered"
    );
    assert_eq!(
        q.total_debt_usd,
        Some(15_000_000_000.0),
        "later 10-Q SeniorNotes footnote must not clobber primary LongTermDebtNoncurrent"
    );
    assert_eq!(
        q.goodwill_intangibles_usd,
        Some(50_000_000_000.0),
        "total intangibles must take precedence over finite-lived subset"
    );
    assert_eq!(
        q.acquisitions_usd,
        Some(-100_000_000.0),
        "net-of-cash acquisitions must preserve signed cash inflow and beat Gross"
    );
    assert_eq!(
        q.operating_lease_liability_usd,
        Some(1_500_000_000.0),
        "current + noncurrent operating lease liability must sum when combined tag absent"
    );
}

#[test]
fn audit_xbrl_debt_inclusive_and_53w_q4_and_20fa() {
    let json = r#"{
      "facts": {
        "us-gaap": {
          "Revenues": {
            "units": {
              "USD": [
                {"start": "2024-01-01", "end": "2024-09-01", "val": 700000000, "form": "10-Q", "fp": "Q3", "filed": "2024-10-01", "accn": "0001-24-0003"},
                {"start": "2024-01-01", "end": "2024-12-29", "val": 1000000000, "form": "10-K", "fp": "FY", "filed": "2025-02-15", "accn": "0001-25-0001"}
              ]
            }
          },
          "LongTermDebtAndCapitalLeaseObligations": {
            "units": {
              "USD": [
                {"end": "2024-12-29", "val": 10000000000, "form": "10-K", "filed": "2025-02-15", "accn": "0001-25-0001"}
              ]
            }
          },
          "LongTermDebtAndCapitalLeaseObligationsCurrent": {
            "units": {
              "USD": [
                {"end": "2024-12-29", "val": 2500000000, "form": "10-K", "filed": "2025-02-15", "accn": "0001-25-0001"}
              ]
            }
          }
        },
        "ifrs-full": {
          "Revenue": {
            "units": {
              "USD": [
                {"start": "2023-01-01", "end": "2023-12-31", "val": 900000000, "form": "20-F/A", "fp": "FY", "filed": "2024-06-01", "accn": "0001-24-0009"}
              ]
            }
          },
          "NoncontrollingInterests": {
            "units": {
              "USD": [
                {"end": "2023-12-31", "val": 400000000, "form": "20-F/A", "filed": "2024-06-01", "accn": "0001-24-0009"}
              ]
            }
          }
        }
      }
    }"#;

    let rows = edgar::parse_xbrl_company_facts_json(json, "TEST").unwrap();
    let q4 = rows
        .iter()
        .find(|r| r.period_end == "2024-12-29" && r.fiscal_period == "Q4");
    assert!(
        q4.is_some(),
        "17-week (119d) Q4 on 53-week calendar must be derived: {rows:#?}"
    );
    assert_eq!(q4.unwrap().revenue_usd, Some(300_000_000.0));
    let fy24 = rows
        .iter()
        .find(|r| r.period_end == "2024-12-29" && r.fiscal_period == "FY")
        .unwrap();
    assert_eq!(
        fy24.total_debt_usd,
        Some(12_500_000_000.0),
        "LongTermDebtAndCapitalLeaseObligations is noncurrent and must add current maturities"
    );
    let fy23 = rows
        .iter()
        .find(|r| r.period_end == "2023-12-31" && r.fiscal_period == "FY");
    assert!(fy23.is_some(), "20-F/A annual filing must be parsed");
    assert_eq!(fy23.unwrap().minority_interest_usd, Some(400_000_000.0));
}

#[test]
fn audit_form4_affirmative_10b5_1_no_discretion_and_ad_code_and_multi_amendment_dedup() {
    let xml = r#"<?xml version="1.0"?>
<ownershipDocument>
  <issuer><issuerCik>0001045810</issuerCik></issuer>
  <aff10b5One>1</aff10b5One>
  <reportingOwner>
    <reportingOwnerId>
      <rptOwnerCik>0001197649</rptOwnerCik>
      <rptOwnerName>JENSEN HUANG</rptOwnerName>
    </reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>1</isDirector>
      <isOfficer>1</isOfficer>
      <officerTitle>CEO</officerTitle>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-01</value></transactionDate>
      <transactionCoding><transactionCode>S</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>1000</value></transactionShares>
        <transactionPricePerShare><value>130.00</value></transactionPricePerShare>
        <transactionAcquiredDisposedCode><value>D</value></transactionAcquiredDisposedCode>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>9000</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
      <ownershipNature>
        <directOrIndirectOwnership><value>D</value></directOrIndirectOwnership>
      </ownershipNature>
      <footnoteId id="F1"/>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-02</value></transactionDate>
      <transactionCoding><transactionCode>G</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>500</value></transactionShares>
        <transactionPricePerShare><value>0</value></transactionPricePerShare>
        <transactionAcquiredDisposedCode><value>A</value></transactionAcquiredDisposedCode>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>9500</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
      <ownershipNature>
        <directOrIndirectOwnership><value>D</value></directOrIndirectOwnership>
      </ownershipNature>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
  <footnotes>
    <footnote id="F1">The reporting person had no discretion over the timing of sales under the Rule 10b5-1 trading plan and cannot modify this Rule 10b5-1 plan.</footnote>
  </footnotes>
</ownershipDocument>"#;

    let res = edgar::parse_form4_xml_strict(
        xml,
        "0001-26-0001",
        "NVDA",
        Some("0001045810"),
        "2026-11-03",
        false,
    );
    assert_eq!(res.transactions.len(), 2);
    assert!(
        res.transactions[0].is_10b5_1,
        "affirmative 10b5-1 footnote saying 'no discretion' / 'cannot modify' must not be negated"
    );
    assert_eq!(
        res.transactions[1].pre_tx_shares,
        Some(9000.0),
        "received gift (G + A) must compute pre_tx_shares = post - shares"
    );

    // Multiple 4/A amendments for the same trade must deduplicate to the latest 4/A.
    let mut a1 = res.transactions[0].clone();
    a1.accession_no = "0001-26-0002".into();
    a1.filing_date = "2026-11-04".into();
    a1.is_amendment = true;
    let mut a2 = a1.clone();
    a2.accession_no = "0001-26-0003".into();
    a2.filing_date = "2026-11-05".into();
    a2.price = 131.0;
    a2.usd_value = 131_000.0;
    let deduped = edgar::dedup_form4_transactions(vec![res.transactions[0].clone(), a1, a2]);
    assert_eq!(deduped.len(), 1, "multiple 4/A amendments must deduplicate");
    assert_eq!(deduped[0].accession_no, "0001-26-0003");
}

#[test]
fn audit_finnhub_zero_market_cap_in_metrics_is_ignored() {
    let body = r#"{"metric": {"marketCapitalization": 0, "52WeekHigh": 0, "52WeekLow": -5}}"#;
    let rec = finnhub::parse_basic_financials_json(body, "TEST").unwrap();
    if let Some(rec) = rec {
        assert_eq!(
            rec.market_cap_usd, None,
            "zero marketCapitalization must not overwrite profile2 market cap"
        );
        assert_eq!(rec.week_52_high, None);
        assert_eq!(rec.week_52_low, None);
    }
}

#[test]
fn audit_kalshi_zero_sentinel_and_onesided_book_and_closed_market_and_nan_candles() {
    // Untraded market with last_price=0, previous_price=0, and one-sided yes_bid=0 / yes_ask=8
    let body = r#"{
      "events": [{
        "event_ticker": "KXTEST",
        "title": "Test events",
        "markets": [
          {
            "ticker": "KXTEST-UNTRADED",
            "title": "Test untraded",
            "status": "active",
            "yes_bid": 0,
            "yes_ask": 8,
            "last_price": 0,
            "previous_price": 0,
            "volume": 0
          },
          {
            "ticker": "KXTEST-NEW",
            "title": "Test newly listed",
            "status": "active",
            "yes_bid": 48,
            "yes_ask": 52,
            "last_price": 50,
            "previous_price": 0,
            "volume": 100
          },
          {
            "ticker": "KXTEST-CLOSED",
            "title": "Test settled",
            "status": "settled",
            "yes_bid": 98,
            "yes_ask": 99,
            "last_price": 99,
            "volume": 50000
          }
        ]
      }]
    }"#;
    let parsed = kalshi::parse_kalshi_events_filtered(body, "test").unwrap();
    assert!(
        !parsed.iter().any(|c| c.external_id == "KXTEST-CLOSED"),
        "settled Kalshi markets must be filtered out"
    );
    let untraded = parsed
        .iter()
        .find(|c| c.external_id == "KXTEST-UNTRADED")
        .unwrap();
    assert_eq!(
        untraded.yes_prob, None,
        "one-sided yes_bid=0 book with last_price=0 must not fabricate a probability"
    );
    let newly_listed = parsed
        .iter()
        .find(|c| c.external_id == "KXTEST-NEW")
        .unwrap();
    assert_eq!(
        newly_listed.signals.price_change_24h, None,
        "previous_price=0 sentinel must not fabricate a +50pp 24h surge"
    );

    let nan_candles =
        r#"{"candlesticks": [{"end_period_ts": 1000, "price": {"close_dollars": "NaN"}}]}"#;
    let (d24, d7, d14) = kalshi::parse_kalshi_candle_deltas(nan_candles, 0.50, 200_000);
    assert_eq!((d24, d7, d14), (None, None, None));
}

#[test]
fn audit_polymarket_multi_outcome_closed_and_us_macro_filter() {
    // 4-outcome market without "Yes" must NOT label outcome[0] as yes_prob.
    let multi = r#"[{
      "id": "m1",
      "question": "What will the Fed do in June?",
      "outcomes": "[\"Cut 50bps\",\"Cut 25bps\",\"Hold\",\"Hike\"]",
      "outcomePrices": "[\"0.05\",\"0.65\",\"0.28\",\"0.02\"]",
      "active": true,
      "closed": false,
      "volumeNum": 50000
    }]"#;
    let meta = polymarket::parse_gamma_market_quote_json(multi, "test");
    assert!(
        meta.is_err() || meta.as_ref().unwrap().1.is_none(),
        "4-outcome non-Yes/No market must not treat outcome[0] as yes_prob: {meta:?}"
    );

    // Standalone closed market in /public-search `markets` fallback must be rejected.
    let closed_search = r#"{
      "events": [],
      "markets": [{
        "id": "m-closed",
        "question": "US recession in 2024?",
        "outcomes": "[\"Yes\",\"No\"]",
        "outcomePrices": "[\"0.0\",\"1.0\"]",
        "active": false,
        "closed": true,
        "volumeNum": 900000
      }]
    }"#;
    let found = polymarket::parse_gamma_search_json(closed_search).unwrap();
    assert!(found.is_empty(), "closed fallback market must be excluded");

    let mk_cand = |title: &str, id: &str| polymarket::PredictionMarketCandidate {
        venue: "polymarket".into(),
        external_id: id.into(),
        title: title.into(),
        yes_prob: Some(0.5),
        volume_usd: Some(50_000.0),
        end_date: Some("2027-01-01T00:00:00Z".into()),
        url: None,
        matched_query: None,
        signals: Default::default(),
        sibling_count: 0,
    };

    // US macro filter: don't reject "won" / "rand", DO reject Iran CPI & HM Treasury.
    assert!(polymarket::is_us_macro_market(&mk_cand(
        "Has the Fed won the inflation fight in 2026?",
        "fed-won-inflation"
    )));
    assert!(!polymarket::is_us_macro_market(&mk_cand(
        "Will Iran CPI inflation exceed 40% in 2026?",
        "iran-cpi-2026"
    )));
    assert!(!polymarket::is_us_macro_market(&mk_cand(
        "Will HM Treasury cut taxes in 2026?",
        "hm-treasury-2026"
    )));
}

#[test]
fn audit_finra_share_class_collision_and_nan_inf_guards() {
    let txt = "\
Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market
20261110|MET A|1000|0|2500|B
20261110|META|8000000|0|15000000|Q
20261110|INFX|inf|0|inf|Q
20261110|BADX|1000|0|500|Q
";
    let wanted: HashSet<String> = ["MET-A", "INFX", "BADX"]
        .into_iter()
        .map(String::from)
        .collect();
    let rows = finra::parse_finra_short_vol_txt(txt, Some(&wanted));
    let meta_pref: Vec<_> = rows.iter().filter(|r| r.symbol == "MET-A").collect();
    assert_eq!(
        meta_pref.len(),
        1,
        "MET A must not be duplicated or overwritten by META: {meta_pref:?}"
    );
    assert_eq!(meta_pref[0].total_vol, 2500.0);
    assert!(!rows.iter().any(|r| r.symbol == "INFX"));
    assert!(!rows.iter().any(|r| r.symbol == "BADX"));
}

#[test]
fn audit_wikipedia_word_boundaries_and_missing_page_and_apewisdom_string_rank() {
    let audit_json = r#"{
      "query": {
        "pages": [{
          "title": "Nvidia",
          "categories": [{"title": "Category:Technology companies of the United States"}],
          "revisions": [{
            "timestamp": "2026-12-08T12:00:00Z",
            "user": "Editor",
            "comment": "Updated market cap surpassing $3T and studied AI chip demand",
            "tags": []
          }]
        }]
      }
    }"#;
    let now_ts = chrono::DateTime::parse_from_rfc3339("2026-12-09T00:00:00Z")
        .unwrap()
        .timestamp();
    let audit =
        wikipedia::parse_wiki_spike_audit_json(audit_json, "NVDA", "Nvidia", now_ts).unwrap();
    assert!(
        !audit.is_obituary_or_bio,
        "'surpassing' and 'studied' must not trigger obituary flag"
    );

    let set_index_json = r#"{
      "query": {
        "pages": [{
          "title": "Apex",
          "categories": [
            {"title": "Category:Set index articles"},
            {"title": "Category:Disambiguation pages"}
          ],
          "revisions": []
        }]
      }
    }"#;
    let set_audit =
        wikipedia::parse_wiki_spike_audit_json(set_index_json, "APX", "Apex", now_ts).unwrap();
    assert!(
        set_audit.is_non_company_page,
        "Category:Set index articles must not clear is_non_company_page"
    );

    let aw = r#"{"results": [{"rank": "1", "ticker": "NVDA", "mentions": "120"}]}"#;
    let rows = apewisdom::parse_apewisdom_json(aw, "2026-12-09", now_ts).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].rank, Some(1));
}

#[test]
fn audit_rss_pre_dedup_limit_utc_date_and_cftc_and_fred_guards() {
    let rss = r#"<?xml version="1.0"?><rss><channel>
      <item><title>Fed holds rates steady - Reuters</title><link>https://news.google.com/a?utm_source=1</link><pubDate>Thu, 03 Dec 2026 16:00:00 UTC</pubDate></item>
      <item><title>Fed holds rates steady - Yahoo</title><link>https://news.google.com/b?utm_source=2</link><pubDate>Thu, 03 Dec 2026 16:05:00 UTC</pubDate></item>
      <item><title>Treasury yields surge on payrolls surprise</title><link>https://example.com/c</link><pubDate>Thu, 03 Dec 2026 17:00:00 UTC</pubDate></item>
    </channel></rss>"#;
    let items = social::parse_rss_feed_filtered(rss, "MACRO", "google_news", "gnews", None, 2);
    assert_eq!(
        items.len(),
        2,
        "UTC timestamps must parse and syndicated duplicates must not starve distinct items: {items:?}"
    );
    assert!(
        items
            .iter()
            .any(|i| i.title_or_text.contains("Treasury yields"))
    );

    // CFTC: malformed date and negative positions must be rejected.
    let cftc_json = r#"[
      {"report_date_as_yyyy_mm_dd": "12/01/2026", "open_interest_all": "1000", "noncomm_positions_long_all": "500", "noncomm_positions_short_all": "200"},
      {"report_date_as_yyyy_mm_dd": "2026-12-01", "open_interest_all": "1000", "noncomm_positions_long_all": "-50", "noncomm_positions_short_all": "200"}
    ]"#;
    let cot = cftc::parse_cftc_cot_json(cftc_json).unwrap();
    assert!(
        cot.is_empty(),
        "malformed CFTC date and negative positions must be dropped: {cot:?}"
    );

    // FRED release dates error JSON must return Err, not Ok(vec![]).
    let fred_err = r#"{"error_code": 400, "error_message": "Bad Request"}"#;
    assert!(
        fred::parse_fred_release_dates_json(fred_err).is_err(),
        "FRED error JSON missing release_dates must fail"
    );
}

#[test]
fn audit_kalshi_notional_value_scales_payout_volume() {
    let payload = r#"{
      "markets": [
        {
          "ticker": "KXTEST-STD",
          "status": "open",
          "title": "Standard $1 Kalshi contract",
          "yes_bid_dollars": "0.49",
          "yes_ask_dollars": "0.51",
          "volume_fp": "5000",
          "volume_24h_fp": "1200"
        },
        {
          "ticker": "KXTEST-TEN",
          "status": "open",
          "title": "Ten-dollar notional Kalshi contract",
          "yes_bid_dollars": "0.49",
          "yes_ask_dollars": "0.51",
          "notional_value_dollars": "10.00",
          "volume_fp": "5000",
          "volume_24h_fp": "1200"
        },
        {
          "ticker": "KXTEST-CENTS",
          "status": "open",
          "title": "Five-dollar cents notional Kalshi contract",
          "yes_bid_dollars": "0.49",
          "yes_ask_dollars": "0.51",
          "notional_value": 500,
          "volume_fp": "1000",
          "volume_24h_fp": "200"
        }
      ]
    }"#;
    let list = kalshi::parse_kalshi_markets_json(payload, "").unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].volume_usd, Some(5_000.0));
    assert_eq!(list[0].signals.volume_24h, Some(1_200.0));
    assert_eq!(
        list[1].volume_usd,
        Some(50_000.0),
        "notional_value_dollars=10.00 must scale contract count to payout notional USD"
    );
    assert_eq!(list[1].signals.volume_24h, Some(12_000.0));
    assert_eq!(
        list[2].volume_usd,
        Some(5_000.0),
        "notional_value=500 cents ($5) must scale contract count to payout notional USD"
    );
    assert_eq!(list[2].signals.volume_24h, Some(1_000.0));
}

#[tokio::test]
async fn audit_edgar_filing_text_diffs_paginates_overflow_files() {
    use crowd_vs_cash::config::AppConfig;
    use crowd_vs_cash::db::Db;
    use crowd_vs_cash::sources::SourceClients;

    let db = Db::open_in_memory().await.unwrap();
    let clients = SourceClients::new(&AppConfig::default()).unwrap();

    // Mega-filer whose `recent` window is flooded with structured notes and only holds two 8-Ks
    // (latest has Item 2.02; older in `recent` has Item 8.01), while the historical 8-K that
    // already reported Item 2.02 lives in `submissions-001.json`.
    let submissions = serde_json::json!({
        "filings": {
            "recent": {
                "accessionNumber": ["0001-26-000100", "0001-26-000099", "0001-26-000098"],
                "filingDate": ["2026-11-15", "2026-10-15", "2026-10-01"],
                "form": ["8-K", "8-K", "424B2"],
                "primaryDocument": ["k1.htm", "k2.htm", "note.htm"],
                "items": [["2.02"], ["8.01"], []],
                "primaryDocDescription": ["8-K", "8-K", "424B2"]
            },
            "files": [
                {
                    "name": "CIK0000019617-submissions-001.json",
                    "filingTo": "2026-09-30"
                }
            ]
        }
    });
    let overflow = serde_json::json!({
        "accessionNumber": ["0001-26-000050", "0001-25-000010"],
        "filingDate": ["2026-07-15", "2025-02-20"],
        "form": ["8-K", "10-K"],
        "primaryDocument": ["k0.htm", "10k.htm"],
        "items": [["2.02"], []],
        "primaryDocDescription": ["8-K", "10-K"]
    });
    db.cache_put(
        "sec:submissions:0000019617",
        &submissions.to_string(),
        3_600,
    )
    .await
    .unwrap();
    db.cache_put(
        "sec:submissions:ov:CIK0000019617-submissions-001.json",
        &overflow.to_string(),
        3_600,
    )
    .await
    .unwrap();

    let diffs = edgar::fetch_filing_text_diffs(&clients, &db, "JPM", "0000019617", false)
        .await
        .unwrap();
    assert!(
        !diffs
            .iter()
            .any(|r| r.form == "8-K" && r.item_code == "2.02"),
        "overflow submission file already contained an 8-K with Item 2.02; must not emit false new-item event: {diffs:?}"
    );
}

#[test]
fn form4_aff10b5_one_and_economic_intent_purification() {
    let today = Utc::now().date_naive();
    let trade_d = (today - chrono::Duration::days(5))
        .format("%Y-%m-%d")
        .to_string();
    let file_d = (today - chrono::Duration::days(4))
        .format("%Y-%m-%d")
        .to_string();

    // 1) <aff10b5One>1</aff10b5One>: Code F tax withholding (500 @ $50) + Code S 10b5-1 sale (200 @ $50)
    let xml_plan_and_f = format!(
        r#"<?xml version="1.0"?>
<ownershipDocument>
  <aff10b5One>1</aff10b5One>
  <reportingOwner>
    <reportingOwnerId><rptOwnerName>ALICE CEO</rptOwnerName></reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>1</isDirector><isOfficer>1</isOfficer><officerTitle>Chief Executive Officer</officerTitle>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>{trade_d}</value></transactionDate>
      <transactionCoding><transactionCode>F</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>500</value></transactionShares>
        <transactionPricePerShare><value>50</value></transactionPricePerShare>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>10000</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionDate><value>{trade_d}</value></transactionDate>
      <transactionCoding><transactionCode>S</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>200</value></transactionShares>
        <transactionPricePerShare><value>50</value></transactionPricePerShare>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>9800</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
</ownershipDocument>"#
    );

    // 2) <aff10b5One>true</aff10b5One>: planned Code P open-market buy
    let xml_planned_buy = format!(
        r#"<?xml version="1.0"?>
<ownershipDocument>
  <aff10b5One>TRUE</aff10b5One>
  <reportingOwner>
    <reportingOwnerId><rptOwnerName>BOB VP</rptOwnerName></reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>0</isDirector><isOfficer>1</isOfficer><officerTitle>VP Finance</officerTitle>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>{trade_d}</value></transactionDate>
      <transactionCoding><transactionCode>P</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>100</value></transactionShares>
        <transactionPricePerShare><value>50</value></transactionPricePerShare>
      </transactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
</ownershipDocument>"#
    );

    // 3) <aff10b5One>0</aff10b5One>: discretionary CFO Code P open-market buy (2000 on 10000 pre -> +20%)
    let xml_cfo_buy = format!(
        r#"<?xml version="1.0"?>
<ownershipDocument>
  <aff10b5One>0</aff10b5One>
  <reportingOwner>
    <reportingOwnerId><rptOwnerName>CAROL CFO</rptOwnerName></reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>0</isDirector><isOfficer>1</isOfficer><officerTitle>Chief Financial Officer</officerTitle>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>{trade_d}</value></transactionDate>
      <transactionCoding><transactionCode>P</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>2000</value></transactionShares>
        <transactionPricePerShare><value>50</value></transactionPricePerShare>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>12000</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
</ownershipDocument>"#
    );

    // 4) Missing <aff10b5One>: director Code P open-market buy (1000 on 10000 pre -> +10%)
    let xml_missing_flag_buy = format!(
        r#"<?xml version="1.0"?>
<ownershipDocument>
  <reportingOwner>
    <reportingOwnerId><rptOwnerName>DAN DIRECTOR</rptOwnerName></reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>1</isDirector><isOfficer>0</isOfficer>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>{trade_d}</value></transactionDate>
      <transactionCoding><transactionCode>P</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>1000</value></transactionShares>
        <transactionPricePerShare><value>50</value></transactionPricePerShare>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>11000</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
</ownershipDocument>"#
    );

    let r1 = edgar::parse_form4_xml_strict(
        &xml_plan_and_f,
        "0001-26-000001",
        "TEST",
        None,
        &file_d,
        false,
    )
    .transactions;
    assert_eq!(r1.len(), 2);
    assert_eq!(r1[0].aff_10b5_1, Some(true));
    assert_eq!(r1[0].tx_class, Form4TxClass::TaxWithholding);
    assert!(r1[0].is_tax_withholding);
    assert_eq!(r1[1].aff_10b5_1, Some(true));
    assert_eq!(r1[1].tx_class, Form4TxClass::Planned10b51Sell);

    let r2 = edgar::parse_form4_xml_strict(
        &xml_planned_buy,
        "0001-26-000002",
        "TEST",
        None,
        &file_d,
        false,
    )
    .transactions;
    assert_eq!(r2[0].aff_10b5_1, Some(true));
    assert_eq!(r2[0].tx_class, Form4TxClass::PlannedOpenMarketBuy);

    let r3 =
        edgar::parse_form4_xml_strict(&xml_cfo_buy, "0001-26-000003", "TEST", None, &file_d, false)
            .transactions;
    assert_eq!(r3[0].aff_10b5_1, Some(false));
    assert_eq!(r3[0].tx_class, Form4TxClass::DiscretionaryOpenMarketBuy);
    assert!(r3[0].is_officer);

    let r4 = edgar::parse_form4_xml_strict(
        &xml_missing_flag_buy,
        "0001-26-000004",
        "TEST",
        None,
        &file_d,
        false,
    )
    .transactions;
    assert_eq!(r4[0].aff_10b5_1, None);
    assert_eq!(r4[0].tx_class, Form4TxClass::DiscretionaryOpenMarketBuy);
    assert!(!r4[0].is_officer);

    let mut all = Vec::new();
    all.extend(r1);
    all.extend(r2);
    all.extend(r3);
    all.extend(r4);

    let stats = compute_insider_stats(&all, true, 30);
    // Code F contributes ZERO to open-market selling buckets
    assert_eq!(stats.other_sells.total_usd, 0.0);
    assert_eq!(stats.plan_10b5_1_sells.total_usd, 10_000.0);
    assert_eq!(stats.tax_withholding_noise_90d_usd, Some(25_000.0));
    // Two distinct discretionary Code P buyers ($100K CFO + $50K Director)
    assert_eq!(stats.discretionary_buys.distinct_insiders, 2);
    assert_eq!(stats.discretionary_buys.total_usd, 150_000.0);
    let cluster = stats
        .discretionary_cluster_buy_30d
        .as_ref()
        .expect("30d discretionary cluster buy should be populated");
    assert_eq!(cluster.distinct_insiders, 2);
    assert_eq!(cluster.c_suite_insiders, 1);
    assert_eq!(cluster.total_usd, 150_000.0);
    assert!((cluster.median_stake_increase_pct.unwrap() - 15.0).abs() < 0.01);
    // C-suite officer buy gets weighted above 1.0x so role-weighted > raw USD
    assert!(
        stats.discretionary_buy_role_weighted_usd.unwrap() > 150_000.0,
        "officer buy must carry weight > 1.0x"
    );
    // Raw 30d net = $150K buys + $5K planned buy - $10K 10b5-1 sell = $145,000
    assert!((stats.net_30d_usd.unwrap() - 145_000.0).abs() < 0.01);
    // Conviction-weighted 30d net = $150K + 0.5*$5K + 0*$10K = $152,500 (10b5-1 sells & Code F = 0)
    assert!((stats.discretionary_net_30d_usd.unwrap() - 152_500.0).abs() < 0.01);
}

#[tokio::test]
async fn acute_sec_events_extracted_from_submissions_with_zero_extra_http_calls() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let subs_json = serde_json::json!({
        "cik": "0000320193",
        "filings": {
            "recent": {
                "accessionNumber": [
                    "0000320193-26-000101",
                    "0000320193-26-000102",
                    "0000320193-26-000103",
                    "0000320193-26-000104"
                ],
                "filingDate": [
                    "2026-11-20",
                    "2026-11-18",
                    "2026-11-15",
                    "2026-11-10"
                ],
                "acceptanceDateTime": [
                    "2026-11-20T21:30:00.000Z",
                    "2026-11-18T16:05:00.000Z",
                    "2026-11-15T18:00:00.000Z",
                    "2026-11-10T22:15:00.000Z"
                ],
                "form": ["8-K", "NT 10-Q", "144", "SC 13D/A"],
                "primaryDocument": ["f8k.htm", "nt10q.htm", "f144.xml", "sc13da.htm"],
                "items": [["2.03", "4.02"], [], [], []]
            },
            "files": []
        }
    })
    .to_string();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let request_count = Arc::new(AtomicUsize::new(0));
    let req_counter = Arc::clone(&request_count);
    let body_arc = Arc::new(subs_json);

    let server = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let counter = Arc::clone(&req_counter);
            let body = Arc::clone(&body_arc);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                counter.fetch_add(1, Ordering::SeqCst);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    *body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let (_svc, db) = common::svc().await;
    let clients =
        crowd_vs_cash::sources::SourceClients::new(&crowd_vs_cash::config::AppConfig::default())
            .unwrap();

    let events = edgar::fetch_acute_events_from_submissions(
        &clients,
        &db,
        "AAPL",
        "0000320193",
        Some(&base_url),
        false,
    )
    .await
    .unwrap();

    assert_eq!(
        request_count.load(Ordering::SeqCst),
        1,
        "extracting 8-K/NT/144/13D acute events must make 0 extra HTTP calls beyond the single submissions fetch"
    );
    let kinds: Vec<SecAcuteEventKind> = events.iter().map(|e| e.event_kind).collect();
    assert!(kinds.contains(&SecAcuteEventKind::Item203DirectFinancialObligation));
    assert!(kinds.contains(&SecAcuteEventKind::Item402NonRelianceRestatement));
    assert!(kinds.contains(&SecAcuteEventKind::LateFilingNt10q));
    assert!(kinds.contains(&SecAcuteEventKind::Form144PlannedSale));
    assert!(kinds.contains(&SecAcuteEventKind::OwnershipSc13d));
    assert!(events.iter().all(|e| e.acceptance_datetime.is_some()));

    // Cached repeat yields 0 additional HTTP requests
    let events_cached = edgar::fetch_acute_events_from_submissions(
        &clients,
        &db,
        "AAPL",
        "0000320193",
        Some(&base_url),
        false,
    )
    .await
    .unwrap();
    assert_eq!(events_cached.len(), events.len());
    assert_eq!(request_count.load(Ordering::SeqCst), 1);

    server.abort();
}

#[tokio::test]
async fn prediction_market_quote_extracts_depth_from_kalshi_and_polymarket() {
    let (_svc, db) = common::svc().await;
    let clients =
        crowd_vs_cash::sources::SourceClients::new(&crowd_vs_cash::config::AppConfig::default())
            .unwrap();

    // Polymarket Gamma string "liquidity" with empty clobTokenIds (single cached fetch)
    db.cache_put(
        "poly:gamma_mkt:depth-slug",
        r#"{
            "slug":"depth-slug",
            "question":"Will depth pass?",
            "outcomes":["Yes","No"],
            "outcomePrices":["0.60","0.40"],
            "clobTokenIds":[],
            "volume":"2500.5",
            "liquidity":"18500.25",
            "spread":"0.02"
        }"#,
        3_600,
    )
    .await
    .unwrap();
    let pq = polymarket::fetch_market_quote(&clients, &db, "depth-slug", false)
        .await
        .unwrap();
    assert_eq!(pq.volume_usd, Some(2_500.5));
    assert_eq!(pq.liquidity_usd, Some(18_500.25));
    assert_eq!(pq.open_interest_usd, None);

    // Kalshi market JSON with open_interest_fp and liquidity_dollars
    db.cache_put(
        "kalshi:mkt:KXDEPTH-TEST",
        r#"{"market":{
            "ticker":"KXDEPTH-TEST",
            "event_ticker":"KXDEPTH",
            "title":"Depth test",
            "yes_bid_dollars":"0.48",
            "yes_ask_dollars":"0.52",
            "last_price_dollars":"0.50",
            "volume_fp":"1500",
            "open_interest_fp":"22000",
            "liquidity_dollars":"12345.67"
        }}"#,
        3_600,
    )
    .await
    .unwrap();
    db.cache_put(
        "kalshi:candles:KXDEPTH-TEST",
        r#"{"candlesticks":[]}"#,
        3_600,
    )
    .await
    .unwrap();
    let kq = kalshi::fetch_market_quote(&clients, &db, "KXDEPTH-TEST", false)
        .await
        .unwrap();
    assert_eq!(kq.volume_usd, Some(1_500.0));
    assert_eq!(kq.open_interest_usd, Some(22_000.0));
    assert_eq!(kq.liquidity_usd, Some(12_345.67));
}

#[tokio::test]
async fn filing_text_diffs_propagate_sec_403_negative_cache_empty_and_check_prev_accession() {
    use crowd_vs_cash::config::AppConfig;
    use crowd_vs_cash::db::Db;
    use crowd_vs_cash::db::repo::FilingTextDiffRecord;
    use crowd_vs_cash::sources::SourceClients;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let mode = Arc::new(AtomicUsize::new(0)); // 0 = 403, 1 = empty-section HTML, 2 = full 10-K HTML
    let doc_hits = Arc::new(AtomicUsize::new(0));
    let mode_srv = Arc::clone(&mode);
    let hits_srv = Arc::clone(&doc_hits);

    let server = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let m = mode_srv.load(Ordering::SeqCst);
            let h = Arc::clone(&hits_srv);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let path = first_line.split_whitespace().nth(1).unwrap_or("");
                let (status, body) = if path.contains("/Archives/edgar/data/") {
                    h.fetch_add(1, Ordering::SeqCst);
                    match m {
                        0 => ("403 Forbidden", "Access Denied".to_string()),
                        1 => (
                            "200 OK",
                            "<html><body><p>Cover page only with no matching section headings.</p></body></html>"
                                .to_string(),
                        ),
                        _ => (
                            "200 OK",
                            format!(
                                "<html><body><p>Item 1A. Risk Factors</p><p>Material risk paragraph for {path} with enough prose length to pass the section extractor cleanly and test diffing.</p><p>Item 1B. Unresolved Staff Comments</p></body></html>"
                            ),
                        ),
                    }
                } else {
                    ("404 Not Found", "not found".to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let db = Db::open_in_memory().await.unwrap();
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "DIFF".into(),
        name: "Diff Test Corp".into(),
        cik: Some("0000123456".into()),
        wiki_slug: None,
        added_at: 0,
    })
    .await
    .unwrap();
    let cfg = AppConfig {
        url_rewrites: vec![("https://www.sec.gov".to_string(), base.clone())],
        retry_max_attempts: Some(0),
        ..AppConfig::default()
    };
    let clients = SourceClients::new(&cfg).unwrap();

    let submissions = serde_json::json!({
        "filings": {
            "recent": {
                "accessionNumber": ["0000123456-26-000002", "0000123456-25-000001"],
                "filingDate": ["2026-02-15", "2025-02-15"],
                "form": ["10-K", "10-K"],
                "primaryDocument": ["curr10k.htm", "prev10k.htm"],
                "items": [[], []],
                "primaryDocDescription": ["10-K", "10-K"]
            },
            "files": []
        }
    });
    db.cache_put(
        "sec:submissions:0000123456",
        &submissions.to_string(),
        3_600,
    )
    .await
    .unwrap();

    // 1. HTTP 403 from SEC must return Err (not Ok(vec![])).
    let err = edgar::fetch_filing_text_diffs(&clients, &db, "DIFF", "0000123456", false)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("HTTP 403"),
        "expected HTTP 403 error, got {err}"
    );

    // 2. Empty-section 10-K pair caches __EMPTY__ and skips re-fetch on second call.
    mode.store(1, Ordering::SeqCst);
    doc_hits.store(0, Ordering::SeqCst);
    let empty_rows = edgar::fetch_filing_text_diffs(&clients, &db, "DIFF", "0000123456", false)
        .await
        .unwrap();
    assert!(empty_rows.is_empty());
    assert_eq!(doc_hits.load(Ordering::SeqCst), 2);
    let empty_rows_cached =
        edgar::fetch_filing_text_diffs(&clients, &db, "DIFF", "0000123456", false)
            .await
            .unwrap();
    assert!(empty_rows_cached.is_empty());
    assert_eq!(
        doc_hits.load(Ordering::SeqCst),
        2,
        "empty diff negative cache must skip redundant 10-K downloads"
    );

    // 3. Existing row with matching accession_no but stale prev_accession must NOT skip re-diff.
    db.upsert_filing_text_diffs(&[FilingTextDiffRecord {
        symbol: "DIFF".into(),
        form: "10-K".into(),
        period_key: "FY2026".into(),
        item_code: "risk_factors".into(),
        accession_no: "0000123456-26-000002".into(),
        prev_accession: Some("0000123456-24-999999".into()), // mismatch vs 25-000001
        filing_date: "2026-02-15".into(),
        added_paragraphs: 1,
        removed_paragraphs: 0,
        jaccard_churn: Some(0.1),
        risk_keywords: None,
        excerpt: None,
        extraction_confidence: "full".into(),
        provenance_json: r#"{"extractor_version":2}"#.into(),
        modal_hardening_count: 0,
        priority_score: 0.0,
        thesis_drift_excerpt: None,
        updated_at: 0,
    }])
    .await
    .unwrap();
    // Clear negative cache by switching mode=2 and using force_refresh=false after removing empty key.
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM raw_http_cache WHERE cache_key LIKE 'sec:diff_empty:%'",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    mode.store(2, Ordering::SeqCst);
    doc_hits.store(0, Ordering::SeqCst);
    let recomputed = edgar::fetch_filing_text_diffs(&clients, &db, "DIFF", "0000123456", false)
        .await
        .unwrap();
    assert!(!recomputed.is_empty());
    assert_eq!(doc_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        recomputed[0].prev_accession.as_deref(),
        Some("0000123456-25-000001")
    );

    server.abort();
}
