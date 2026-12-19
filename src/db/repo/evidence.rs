use std::collections::BTreeSet;

use chrono::Utc;
use rusqlite::{Connection, Transaction, params};

use crate::db::Db;
use crate::error::Result;

use super::TextEvidenceRecord;

pub(crate) fn upsert_text_evidence_tx(
    tx: &Transaction<'_>,
    items: &[TextEvidenceRecord],
) -> rusqlite::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    {
        let mut stmt = tx.prepare_cached(
            r"
            INSERT INTO text_evidence (id, symbol, source, published_at, title_or_text, url)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(symbol, id) DO UPDATE SET
                title_or_text = excluded.title_or_text,
                url = COALESCE(excluded.url, text_evidence.url)
            ",
        )?;
        for item in items {
            stmt.execute(params![
                item.id,
                item.symbol,
                item.source,
                item.published_at,
                item.title_or_text,
                item.url,
            ])?;
        }
    }
    let now = Utc::now().timestamp();
    let news_cutoff = now - 120 * 86_400;
    let filing_cutoff = now - 180 * 86_400;
    let symbols: BTreeSet<&str> = items.iter().map(|item| item.symbol.as_str()).collect();
    let mut del_stmt = tx.prepare_cached(
        "DELETE FROM text_evidence
         WHERE symbol = ?1
           AND published_at < CASE WHEN source = 'sec_filing' THEN ?2 ELSE ?3 END",
    )?;
    for symbol in symbols {
        del_stmt.execute(params![symbol, filing_cutoff, news_cutoff])?;
    }
    Ok(())
}

pub(crate) fn query_text_evidence_conn(
    conn: &Connection,
    symbol: &str,
    sources: &[&str],
    since_ts: Option<i64>,
    limit: i64,
) -> rusqlite::Result<Vec<TextEvidenceRecord>> {
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; sources.len()].join(", ");
    let since_clause = if since_ts.is_some() {
        "AND published_at >= ? "
    } else {
        ""
    };
    let sql = format!(
        "SELECT id, symbol, source, published_at, title_or_text, url FROM text_evidence WHERE symbol = ? {since_clause}AND source IN ({placeholders}) ORDER BY published_at DESC LIMIT ?"
    );
    let mut dyn_params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(sources.len() + 3);
    dyn_params.push(&symbol);
    if let Some(ts) = since_ts.as_ref() {
        dyn_params.push(ts);
    }
    for s in sources {
        dyn_params.push(s);
    }
    dyn_params.push(&limit);

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(dyn_params.as_slice(), |r| {
            Ok(TextEvidenceRecord {
                id: r.get(0)?,
                symbol: r.get(1)?,
                source: r.get(2)?,
                published_at: r.get(3)?,
                title_or_text: r.get(4)?,
                url: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

impl Db {
    pub async fn upsert_text_evidence(&self, items: &[TextEvidenceRecord]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        self.upsert_text_evidence_owned(items.to_vec()).await
    }

    pub(crate) async fn upsert_text_evidence_owned(
        &self,
        items: Vec<TextEvidenceRecord>,
    ) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        self.with_tx(move |tx| upsert_text_evidence_tx(tx, &items))
            .await
    }

    pub async fn get_recent_text_evidence(
        &self,
        symbol: &str,
        sources: &[&str],
        limit: i64,
    ) -> Result<Vec<TextEvidenceRecord>> {
        self.query_text_evidence(symbol, sources, None, limit).await
    }

    pub async fn get_text_evidence_since(
        &self,
        symbol: &str,
        sources: &[&str],
        since_ts: i64,
        limit: i64,
    ) -> Result<Vec<TextEvidenceRecord>> {
        self.query_text_evidence(symbol, sources, Some(since_ts), limit)
            .await
    }

    async fn query_text_evidence(
        &self,
        symbol: &str,
        sources: &[&str],
        since_ts: Option<i64>,
        limit: i64,
    ) -> Result<Vec<TextEvidenceRecord>> {
        if sources.is_empty() {
            return Ok(Vec::new());
        }
        let symbol = symbol.to_string();
        let owned_sources: Vec<String> = sources
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        self.with_conn(move |conn| {
            let refs: Vec<&str> = owned_sources.iter().map(String::as_str).collect();
            query_text_evidence_conn(conn, &symbol, &refs, since_ts, limit)
        })
        .await
    }
}

/// Build the canonical EDGAR Archives directory URL (`.../data/{unpadded_cik}/`) from an optional CIK.
#[must_use]
pub fn edgar_archives_base_url(cik: Option<&str>) -> Option<String> {
    let cik_digits = cik
        .map(str::trim)
        .filter(|c| !c.is_empty())?
        .trim_start_matches('0');
    if cik_digits.is_empty() || !cik_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!(
        "https://www.sec.gov/Archives/edgar/data/{cik_digits}/"
    ))
}

/// Build a direct clickable SEC EDGAR Archives index URL from an optional CIK and accession number.
#[must_use]
pub fn edgar_filing_index_url(cik: Option<&str>, accession_no: &str) -> Option<String> {
    let base = edgar_archives_base_url(cik)?;
    let acc = accession_no.trim();
    if acc.is_empty()
        || !acc.chars().all(|c| c.is_ascii_digit() || c == '-')
        || !acc.chars().any(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(format!("{base}{}/{acc}-index.htm", acc.replace('-', "")))
}

/// Build a direct clickable FRED series URL for non-derived FRED series IDs.
#[must_use]
pub fn fred_series_url(series_id: &str) -> Option<String> {
    let id = series_id.trim();
    if id.is_empty()
        || id.starts_with("DERIVED_")
        || id.starts_with("TREASURY_")
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    Some(format!("https://fred.stlouisfed.org/series/{id}"))
}

/// Resolve a clickable prediction-market URL, preserving an existing HTTP(S) URL or deriving by venue.
#[must_use]
pub fn prediction_market_url(
    venue: &str,
    external_id: &str,
    existing_url: Option<&str>,
) -> Option<String> {
    if let Some(url) = existing_url.map(str::trim)
        && (url.starts_with("https://") || url.starts_with("http://"))
    {
        return Some(url.to_string());
    }
    let id = external_id.trim();
    if id.is_empty() {
        return None;
    }
    match venue.trim().to_ascii_lowercase().as_str() {
        "kalshi" => Some(format!(
            "https://kalshi.com/markets/{}",
            id.to_ascii_lowercase()
        )),
        "polymarket"
            if !id.starts_with("0x")
                && !id.starts_with("0X")
                && id.chars().any(|c| c.is_ascii_alphabetic())
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') =>
        {
            Some(format!("https://polymarket.com/event/{id}"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{edgar_filing_index_url, fred_series_url, prediction_market_url};

    #[test]
    fn edgar_filing_index_url_unpads_cik_and_strips_dashes() {
        assert_eq!(
            edgar_filing_index_url(Some("0000320193"), "0000320193-26-000001").as_deref(),
            Some(
                "https://www.sec.gov/Archives/edgar/data/320193/000032019326000001/0000320193-26-000001-index.htm"
            )
        );
        assert_eq!(edgar_filing_index_url(None, "0000320193-26-000001"), None);
        assert_eq!(
            edgar_filing_index_url(Some("0000"), "0000320193-26-000001"),
            None
        );
        assert_eq!(
            edgar_filing_index_url(Some("abc"), "0000320193-26-000001"),
            None
        );
        assert_eq!(
            edgar_filing_index_url(Some("123/45"), "0000320193-26-000001"),
            None
        );
        assert_eq!(edgar_filing_index_url(Some("0000320193"), "  "), None);
        assert_eq!(
            edgar_filing_index_url(Some("0000320193"), "0000320193/bad"),
            None
        );
    }

    #[test]
    fn fred_series_url_excludes_derived_and_treasury_series() {
        assert_eq!(
            fred_series_url("BAMLH0A0HYM2").as_deref(),
            Some("https://fred.stlouisfed.org/series/BAMLH0A0HYM2")
        );
        assert_eq!(fred_series_url("DERIVED_NET_LIQUIDITY"), None);
        assert_eq!(fred_series_url("TREASURY_DAILY_TGA"), None);
        assert_eq!(fred_series_url(""), None);
        assert_eq!(fred_series_url("BAD/ID"), None);
    }

    #[test]
    fn prediction_market_url_prefers_existing_http_and_derives_fallbacks() {
        assert_eq!(
            prediction_market_url(
                "kalshi",
                "KXFED-26JUN",
                Some("https://kalshi.com/markets/custom")
            )
            .as_deref(),
            Some("https://kalshi.com/markets/custom")
        );
        assert_eq!(
            prediction_market_url("kalshi", "KXFED-26JUN", None).as_deref(),
            Some("https://kalshi.com/markets/kxfed-26jun")
        );
        assert_eq!(
            prediction_market_url("polymarket", "fed-cut-june", None).as_deref(),
            Some("https://polymarket.com/event/fed-cut-june")
        );
        // Numeric CLOB token IDs and 0x hex IDs do not form valid /event/ slugs when url is missing
        assert_eq!(
            prediction_market_url(
                "polymarket",
                "21742633143463906290569050155826241533067272736897614950488156847949938836455",
                None
            ),
            None
        );
        assert_eq!(
            prediction_market_url("polymarket", "0xdeadbeef1234", None),
            None
        );
        assert_eq!(prediction_market_url("other", "abc", None), None);
        assert_eq!(prediction_market_url("kalshi", " ", None), None);
    }
}
