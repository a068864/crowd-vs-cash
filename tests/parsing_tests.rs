use std::collections::HashSet;

use crowd_vs_cash::sources::{edgar, finra, gdelt, kalshi, polymarket, social, wikipedia};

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

    let rows = edgar::parse_form4_xml(xml, "0001234567-26-000001", "NVDA", "2026-11-24");
    assert_eq!(rows.len(), 2, "must include only P and S open-market trades");
    assert_eq!(rows[0].tx_code, "P");
    assert_eq!(rows[0].insider_name, "JANE DOE");
    assert_eq!(rows[0].insider_title, "Chief Financial Officer, Director");
    assert!((rows[0].usd_value - 125_500.0).abs() < 1e-6);
    assert!(rows[0].is_10b5_1);

    assert_eq!(rows[1].tx_code, "S");
    assert!((rows[1].usd_value - 330_066.0).abs() < 1e-6);
    assert!(rows[1].is_10b5_1);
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
fn parses_gdelt_timeline_and_artlist() {
    let timeline = r#"{
      "timeline": [{
        "series": "Average Tone",
        "data": [
          {"date": "20261101T000000Z", "value": -2.0},
          {"date": "20261101T120000Z", "value": -4.0},
          {"date": "20261102T000000Z", "value": 1.5}
        ]
      }]
    }"#;
    let daily = gdelt::parse_gdelt_timeline_json(timeline).unwrap();
    assert_eq!(daily.len(), 2);
    assert_eq!(daily[0].0, "2026-11-01");
    assert!((daily[0].1 - (-3.0)).abs() < 1e-9);
    assert_eq!(daily[1].0, "2026-11-02");

    let artlist = r#"{
      "articles": [{
        "url": "https://example.com/news/1",
        "title": "Hyperscalers debate AI capex &amp; GPU margins",
        "seendate": "20261120T153000Z",
        "domain": "example.com",
        "language": "English"
      }]
    }"#;
    let ev = gdelt::parse_gdelt_artlist_json(artlist, "NVDA");
    assert_eq!(ev.len(), 1);
    assert!(ev[0].title_or_text.contains("GPU margins"));
    assert!(!ev[0].title_or_text.contains("&amp;"));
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
          "active": true,
          "closed": false
        }]
      }]
    }"#;
    let p_hits = polymarket::parse_gamma_search_json(poly);
    assert_eq!(p_hits.len(), 1);
    assert_eq!(p_hits[0].external_id, "111111111111111111111111");
    assert!((p_hits[0].yes_prob.unwrap() - 0.64).abs() < 1e-6);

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
    let k_hits = kalshi::parse_kalshi_events_filtered(kalshi_ev, "fed");
    assert_eq!(k_hits.len(), 1);
    assert!((k_hits[0].yes_prob.unwrap() - 0.42).abs() < 1e-6);

    let hn = r#"{
      "hits": [{
        "objectID": "44444",
        "comment_text": "Custom ASICs vs Nvidia GPUs<p>Watch: https:&#x2F;&#x2F;spam.link&#x2F;video",
        "created_at_i": 1796000000,
        "points": 182
      }]
    }"#;
    let hn_items = social::parse_hn_json(hn, "NVDA");
    assert_eq!(hn_items.len(), 1);
    assert!(hn_items[0].title_or_text.contains("[HN 182pts]"));
    assert!(hn_items[0].title_or_text.contains("GPUs Watch:"));
    assert!(!hn_items[0].title_or_text.contains("https://"));
    assert!(!hn_items[0].title_or_text.contains("&#x2F;"));

    let rss = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
  <item>
    <title>Nvidia shares surge as AI spending accelerates - Reuters</title>
    <link>https://news.google.com/rss/articles/abc</link>
    <pubDate>Thu, 03 Dec 2026 14:30:00 GMT</pubDate>
  </item>
</channel></rss>"#;
    let gnews = social::parse_google_news_rss(rss, "NVDA", 5);
    assert_eq!(gnews.len(), 1);
    assert_eq!(gnews[0].source, "google_news");
    assert!(gnews[0].title_or_text.contains("Reuters"));
}
