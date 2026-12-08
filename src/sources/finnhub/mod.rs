mod client;
mod earnings;
mod fundamentals;
mod news;

use std::time::Duration;

use crate::db::Db;
use crate::db::repo::{
    AnalystRecommendationRecord, CompanyValuationRecord, EarningsRecord, MarketQuoteRecord,
    TextEvidenceRecord,
};
use crate::error::SourceErrorRecord;
use crate::sources::SourceClients;

pub use earnings::{
    EarningsCalendarData, fetch_earnings_calendar, fetch_earnings_surprises,
    fetch_market_earnings_calendar_snapshots, parse_earnings_calendar_json,
    parse_earnings_surprises_json, parse_market_earnings_calendar_snapshots,
};
pub use fundamentals::{
    FinnhubMetricSeries, fetch_basic_financials, fetch_profile2, fetch_quote,
    fetch_recommendations, parse_basic_financials_json, parse_profile2_json, parse_quote_json,
    parse_recommendations_json,
};
pub use news::{fetch_company_news_90d, parse_company_news_json, parse_company_news_json_filtered};

const FINNHUB_TICKER_DEADLINE: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Default)]
pub struct FinnhubTickerData {
    pub quote: Option<MarketQuoteRecord>,
    pub news: Vec<TextEvidenceRecord>,
    pub recommendations: Vec<AnalystRecommendationRecord>,
    pub earnings_surprises: Vec<EarningsRecord>,
    pub earnings_calendar: Option<EarningsCalendarData>,
    pub profile2: Option<CompanyValuationRecord>,
    pub basic_financials: Option<CompanyValuationRecord>,
    pub errors: Vec<SourceErrorRecord>,
}

/// Fetches all applicable Finnhub free-tier endpoints concurrently for a ticker.
/// Returns an empty `FinnhubTickerData` if `FINNHUB_API_KEY` is not configured.
pub async fn fetch_finnhub_for_ticker(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    company_name: &str,
    force_refresh: bool,
) -> FinnhubTickerData {
    if clients.finnhub_http.is_none() {
        return FinnhubTickerData::default();
    }

    // Serialize Finnhub across concurrent tickers so 4 tickers don't interleave on the
    // 25 req/min limiter and starve each other into timeouts; start the deadline after acquiring.
    let Ok(_permit) = clients.finnhub_sem.acquire().await else {
        return FinnhubTickerData::default();
    };

    let mut out = FinnhubTickerData::default();
    let Ok((quote_res, news_res, rec_res, earn_res, cal_res, prof_res, metric_res)) =
        tokio::time::timeout(FINNHUB_TICKER_DEADLINE, async {
            tokio::join!(
                fetch_quote(clients, db, symbol, force_refresh),
                fetch_company_news_90d(clients, db, symbol, Some(company_name), force_refresh),
                fetch_recommendations(clients, db, symbol, force_refresh),
                fetch_earnings_surprises(clients, db, symbol, force_refresh),
                fetch_earnings_calendar(clients, db, symbol, force_refresh),
                fetch_profile2(clients, db, symbol, force_refresh),
                fetch_basic_financials(clients, db, symbol, force_refresh),
            )
        })
        .await
    else {
        out.errors.push(SourceErrorRecord::new(
            "finnhub",
            format!(
                "{symbol}: timed out after {} seconds",
                FINNHUB_TICKER_DEADLINE.as_secs()
            ),
        ));
        return out;
    };

    match quote_res {
        Ok(q) => out.quote = q,
        Err(e) => out
            .errors
            .push(SourceErrorRecord::new("finnhub_quote", e.to_string())),
    }
    match news_res {
        Ok(items) => out.news = items,
        Err(e) => out
            .errors
            .push(SourceErrorRecord::new("finnhub_news", e.to_string())),
    }
    match rec_res {
        Ok(recs) => out.recommendations = recs,
        Err(e) => out
            .errors
            .push(SourceErrorRecord::new("finnhub_ratings", e.to_string())),
    }
    match earn_res {
        Ok(rows) => out.earnings_surprises = rows,
        Err(e) => out
            .errors
            .push(SourceErrorRecord::new("finnhub_earnings", e.to_string())),
    }
    match cal_res {
        Ok(cal) => out.earnings_calendar = Some(cal),
        Err(e) => out
            .errors
            .push(SourceErrorRecord::new("finnhub_calendar", e.to_string())),
    }
    match prof_res {
        Ok(rec) => out.profile2 = rec,
        Err(e) => out
            .errors
            .push(SourceErrorRecord::new("finnhub_profile2", e.to_string())),
    }
    match metric_res {
        Ok(rec) => out.basic_financials = rec,
        Err(e) => out
            .errors
            .push(SourceErrorRecord::new("finnhub_metrics", e.to_string())),
    }
    out
}
