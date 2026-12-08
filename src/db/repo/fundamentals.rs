use rusqlite::{OptionalExtension, params};

use crate::db::Db;
use crate::error::Result;

use super::{
    AnalystRecommendationRecord, CompanyValuationRecord, EarningsRecord, EpsEstimateSnapshotRecord,
    MarketQuoteRecord, SecXbrlQuarterRecord,
};

pub const EPS_SNAPSHOT_RETENTION_DAYS: i64 = 120;

impl Db {
    pub async fn upsert_sec_xbrl_quarters(&self, rows: &[SecXbrlQuarterRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO sec_xbrl_quarters
                        (symbol, period_end, fiscal_period, form, revenue_usd, eps_diluted,
                         operating_income_usd, da_usd, net_income_usd, ocf_usd, capex_usd, buybacks_usd,
                         cash_st_inv_usd, total_debt_usd, equity_usd, diluted_shares,
                         total_assets_usd, current_assets_usd, current_liabilities_usd,
                         accounts_receivable_usd, inventory_usd, ppe_net_usd,
                         goodwill_intangibles_usd, operating_lease_liability_usd, sbc_usd,
                         interest_expense_usd, cogs_usd, sga_usd, total_liabilities_usd,
                         dividends_paid_usd, acquisitions_usd,
                         debt_repayment_usd, debt_issuance_usd, cash_change_usd,
                         accession_no, fact_provenance_json, currency,
                         filed_date, updated_at, preferred_stock_usd, minority_interest_usd)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                            ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30,
                            ?31, ?32, ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41)
                    ON CONFLICT(symbol, period_end, fiscal_period) DO UPDATE SET
                        form = excluded.form,
                        revenue_usd = COALESCE(excluded.revenue_usd, sec_xbrl_quarters.revenue_usd),
                        eps_diluted = COALESCE(excluded.eps_diluted, sec_xbrl_quarters.eps_diluted),
                        operating_income_usd = COALESCE(excluded.operating_income_usd, sec_xbrl_quarters.operating_income_usd),
                        da_usd = COALESCE(excluded.da_usd, sec_xbrl_quarters.da_usd),
                        net_income_usd = COALESCE(excluded.net_income_usd, sec_xbrl_quarters.net_income_usd),
                        ocf_usd = COALESCE(excluded.ocf_usd, sec_xbrl_quarters.ocf_usd),
                        capex_usd = COALESCE(excluded.capex_usd, sec_xbrl_quarters.capex_usd),
                        buybacks_usd = COALESCE(excluded.buybacks_usd, sec_xbrl_quarters.buybacks_usd),
                        cash_st_inv_usd = COALESCE(excluded.cash_st_inv_usd, sec_xbrl_quarters.cash_st_inv_usd),
                        total_debt_usd = COALESCE(excluded.total_debt_usd, sec_xbrl_quarters.total_debt_usd),
                        equity_usd = COALESCE(excluded.equity_usd, sec_xbrl_quarters.equity_usd),
                        diluted_shares = COALESCE(excluded.diluted_shares, sec_xbrl_quarters.diluted_shares),
                        total_assets_usd = COALESCE(excluded.total_assets_usd, sec_xbrl_quarters.total_assets_usd),
                        current_assets_usd = COALESCE(excluded.current_assets_usd, sec_xbrl_quarters.current_assets_usd),
                        current_liabilities_usd = COALESCE(excluded.current_liabilities_usd, sec_xbrl_quarters.current_liabilities_usd),
                        accounts_receivable_usd = COALESCE(excluded.accounts_receivable_usd, sec_xbrl_quarters.accounts_receivable_usd),
                        inventory_usd = COALESCE(excluded.inventory_usd, sec_xbrl_quarters.inventory_usd),
                        ppe_net_usd = COALESCE(excluded.ppe_net_usd, sec_xbrl_quarters.ppe_net_usd),
                        goodwill_intangibles_usd = COALESCE(excluded.goodwill_intangibles_usd, sec_xbrl_quarters.goodwill_intangibles_usd),
                        operating_lease_liability_usd = COALESCE(excluded.operating_lease_liability_usd, sec_xbrl_quarters.operating_lease_liability_usd),
                        sbc_usd = COALESCE(excluded.sbc_usd, sec_xbrl_quarters.sbc_usd),
                        interest_expense_usd = COALESCE(excluded.interest_expense_usd, sec_xbrl_quarters.interest_expense_usd),
                        cogs_usd = COALESCE(excluded.cogs_usd, sec_xbrl_quarters.cogs_usd),
                        sga_usd = COALESCE(excluded.sga_usd, sec_xbrl_quarters.sga_usd),
                        total_liabilities_usd = COALESCE(excluded.total_liabilities_usd, sec_xbrl_quarters.total_liabilities_usd),
                        dividends_paid_usd = COALESCE(excluded.dividends_paid_usd, sec_xbrl_quarters.dividends_paid_usd),
                        acquisitions_usd = COALESCE(excluded.acquisitions_usd, sec_xbrl_quarters.acquisitions_usd),
                        debt_repayment_usd = COALESCE(excluded.debt_repayment_usd, sec_xbrl_quarters.debt_repayment_usd),
                        debt_issuance_usd = COALESCE(excluded.debt_issuance_usd, sec_xbrl_quarters.debt_issuance_usd),
                        cash_change_usd = COALESCE(excluded.cash_change_usd, sec_xbrl_quarters.cash_change_usd),
                        accession_no = COALESCE(excluded.accession_no, sec_xbrl_quarters.accession_no),
                        fact_provenance_json = COALESCE(excluded.fact_provenance_json, sec_xbrl_quarters.fact_provenance_json),
                        currency = COALESCE(excluded.currency, sec_xbrl_quarters.currency),
                        filed_date = COALESCE(excluded.filed_date, sec_xbrl_quarters.filed_date),
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.symbol,
                        row.period_end,
                        row.fiscal_period,
                        row.form,
                        row.revenue_usd,
                        row.eps_diluted,
                        row.operating_income_usd,
                        row.da_usd,
                        row.net_income_usd,
                        row.ocf_usd,
                        row.capex_usd,
                        row.buybacks_usd,
                        row.cash_st_inv_usd,
                        row.total_debt_usd,
                        row.equity_usd,
                        row.diluted_shares,
                        row.total_assets_usd,
                        row.current_assets_usd,
                        row.current_liabilities_usd,
                        row.accounts_receivable_usd,
                        row.inventory_usd,
                        row.ppe_net_usd,
                        row.goodwill_intangibles_usd,
                        row.operating_lease_liability_usd,
                        row.sbc_usd,
                        row.interest_expense_usd,
                        row.cogs_usd,
                        row.sga_usd,
                        row.total_liabilities_usd,
                        row.dividends_paid_usd,
                        row.acquisitions_usd,
                        row.debt_repayment_usd,
                        row.debt_issuance_usd,
                        row.cash_change_usd,
                        row.accession_no,
                        row.fact_provenance_json,
                        row.currency,
                        row.filed_date,
                        row.updated_at,
                        row.preferred_stock_usd,
                        row.minority_interest_usd,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_sec_xbrl_quarters(
        &self,
        symbol: &str,
        limit: i64,
    ) -> Result<Vec<SecXbrlQuarterRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, period_end, fiscal_period, form, revenue_usd, eps_diluted,
                       operating_income_usd, da_usd, net_income_usd, ocf_usd, capex_usd, buybacks_usd,
                       cash_st_inv_usd, total_debt_usd, equity_usd, diluted_shares,
                       total_assets_usd, current_assets_usd, current_liabilities_usd,
                       accounts_receivable_usd, inventory_usd, ppe_net_usd,
                       goodwill_intangibles_usd, operating_lease_liability_usd, sbc_usd,
                       interest_expense_usd, cogs_usd, sga_usd, total_liabilities_usd,
                       dividends_paid_usd, acquisitions_usd,
                       debt_repayment_usd, debt_issuance_usd, cash_change_usd,
                       accession_no, fact_provenance_json, currency,
                       filed_date, updated_at, preferred_stock_usd, minority_interest_usd
                FROM sec_xbrl_quarters
                WHERE symbol = ?1
                ORDER BY period_end DESC, fiscal_period DESC
                LIMIT ?2
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol, limit], |r| {
                    Ok(SecXbrlQuarterRecord {
                        symbol: r.get(0)?,
                        period_end: r.get(1)?,
                        fiscal_period: r.get(2)?,
                        form: r.get(3)?,
                        revenue_usd: r.get(4)?,
                        eps_diluted: r.get(5)?,
                        operating_income_usd: r.get(6)?,
                        da_usd: r.get(7)?,
                        net_income_usd: r.get(8)?,
                        ocf_usd: r.get(9)?,
                        capex_usd: r.get(10)?,
                        buybacks_usd: r.get(11)?,
                        cash_st_inv_usd: r.get(12)?,
                        total_debt_usd: r.get(13)?,
                        equity_usd: r.get(14)?,
                        diluted_shares: r.get(15)?,
                        total_assets_usd: r.get(16)?,
                        current_assets_usd: r.get(17)?,
                        current_liabilities_usd: r.get(18)?,
                        accounts_receivable_usd: r.get(19)?,
                        inventory_usd: r.get(20)?,
                        ppe_net_usd: r.get(21)?,
                        goodwill_intangibles_usd: r.get(22)?,
                        operating_lease_liability_usd: r.get(23)?,
                        sbc_usd: r.get(24)?,
                        interest_expense_usd: r.get(25)?,
                        cogs_usd: r.get(26)?,
                        sga_usd: r.get(27)?,
                        total_liabilities_usd: r.get(28)?,
                        dividends_paid_usd: r.get(29)?,
                        acquisitions_usd: r.get(30)?,
                        debt_repayment_usd: r.get(31)?,
                        debt_issuance_usd: r.get(32)?,
                        cash_change_usd: r.get(33)?,
                        accession_no: r.get(34)?,
                        fact_provenance_json: r.get(35)?,
                        currency: r.get(36)?,
                        filed_date: r.get(37)?,
                        updated_at: r.get(38)?,
                        preferred_stock_usd: r.get(39)?,
                        minority_interest_usd: r.get(40)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_company_valuation(&self, rec: &CompanyValuationRecord) -> Result<()> {
        let rec = rec.clone();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO company_valuation_cache
                    (symbol, source, currency, finnhub_industry, market_cap_usd, shares_outstanding,
                     pe_ttm, forward_pe, pb_annual, equity_p_fcf_ttm, ev_to_ebitda_ttm,
                     operating_margin_ttm_pct, week_52_high, week_52_low, series_json, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                ON CONFLICT(symbol) DO UPDATE SET
                    source = excluded.source,
                    currency = COALESCE(excluded.currency, company_valuation_cache.currency),
                    finnhub_industry = COALESCE(excluded.finnhub_industry, company_valuation_cache.finnhub_industry),
                    market_cap_usd = COALESCE(excluded.market_cap_usd, company_valuation_cache.market_cap_usd),
                    shares_outstanding = COALESCE(excluded.shares_outstanding, company_valuation_cache.shares_outstanding),
                    pe_ttm = COALESCE(excluded.pe_ttm, company_valuation_cache.pe_ttm),
                    forward_pe = COALESCE(excluded.forward_pe, company_valuation_cache.forward_pe),
                    pb_annual = COALESCE(excluded.pb_annual, company_valuation_cache.pb_annual),
                    equity_p_fcf_ttm = COALESCE(excluded.equity_p_fcf_ttm, company_valuation_cache.equity_p_fcf_ttm),
                    ev_to_ebitda_ttm = COALESCE(excluded.ev_to_ebitda_ttm, company_valuation_cache.ev_to_ebitda_ttm),
                    operating_margin_ttm_pct = COALESCE(excluded.operating_margin_ttm_pct, company_valuation_cache.operating_margin_ttm_pct),
                    week_52_high = COALESCE(excluded.week_52_high, company_valuation_cache.week_52_high),
                    week_52_low = COALESCE(excluded.week_52_low, company_valuation_cache.week_52_low),
                    series_json = COALESCE(excluded.series_json, company_valuation_cache.series_json),
                    updated_at = excluded.updated_at
                "#,
                params![
                    rec.symbol,
                    rec.source,
                    rec.currency,
                    rec.finnhub_industry,
                    rec.market_cap_usd,
                    rec.shares_outstanding,
                    rec.pe_ttm,
                    rec.forward_pe,
                    rec.pb_annual,
                    rec.equity_p_fcf_ttm,
                    rec.ev_to_ebitda_ttm,
                    rec.operating_margin_ttm_pct,
                    rec.week_52_high,
                    rec.week_52_low,
                    rec.series_json,
                    rec.updated_at,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_company_valuation(
        &self,
        symbol: &str,
    ) -> Result<Option<CompanyValuationRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                r#"
                SELECT symbol, source, currency, finnhub_industry, market_cap_usd, shares_outstanding,
                       pe_ttm, forward_pe, pb_annual, equity_p_fcf_ttm, ev_to_ebitda_ttm,
                       operating_margin_ttm_pct, week_52_high, week_52_low, series_json, updated_at
                FROM company_valuation_cache
                WHERE symbol = ?1
                "#,
                params![symbol],
                |r| {
                    Ok(CompanyValuationRecord {
                        symbol: r.get(0)?,
                        source: r.get(1)?,
                        currency: r.get(2)?,
                        finnhub_industry: r.get(3)?,
                        market_cap_usd: r.get(4)?,
                        shares_outstanding: r.get(5)?,
                        pe_ttm: r.get(6)?,
                        forward_pe: r.get(7)?,
                        pb_annual: r.get(8)?,
                        equity_p_fcf_ttm: r.get(9)?,
                        ev_to_ebitda_ttm: r.get(10)?,
                        operating_margin_ttm_pct: r.get(11)?,
                        week_52_high: r.get(12)?,
                        week_52_low: r.get(13)?,
                        series_json: r.get(14)?,
                        updated_at: r.get(15)?,
                    })
                },
            )
            .optional()
        })
        .await
    }

    pub async fn upsert_eps_estimate_snapshots(
        &self,
        rows: &[EpsEstimateSnapshotRecord],
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO eps_estimate_snapshots
                        (symbol, target_period, captured_date, eps_estimate, revenue_est)
                    VALUES (?1, ?2, ?3, ?4, ?5)
                    ON CONFLICT(symbol, target_period, captured_date) DO UPDATE SET
                        eps_estimate = excluded.eps_estimate,
                        revenue_est = COALESCE(excluded.revenue_est, eps_estimate_snapshots.revenue_est)
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.symbol,
                        row.target_period,
                        row.captured_date,
                        row.eps_estimate,
                        row.revenue_est,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_eps_estimate_snapshots(
        &self,
        symbol: &str,
        target_period: &str,
    ) -> Result<Vec<EpsEstimateSnapshotRecord>> {
        let symbol = symbol.to_string();
        let target_period = target_period.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, target_period, captured_date, eps_estimate, revenue_est
                FROM eps_estimate_snapshots
                WHERE symbol = ?1 AND target_period = ?2
                ORDER BY captured_date ASC
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol, target_period], |r| {
                    Ok(EpsEstimateSnapshotRecord {
                        symbol: r.get(0)?,
                        target_period: r.get(1)?,
                        captured_date: r.get(2)?,
                        eps_estimate: r.get(3)?,
                        revenue_est: r.get(4)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn prune_old_eps_snapshots(&self, before_date: &str) -> Result<usize> {
        let before_date = before_date.to_string();
        self.with_conn(move |conn| {
            let n = conn.execute(
                "DELETE FROM eps_estimate_snapshots WHERE captured_date < ?1",
                params![before_date],
            )?;
            Ok(n)
        })
        .await
    }

    pub async fn upsert_analyst_recommendations(
        &self,
        rows: &[AnalystRecommendationRecord],
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    r#"
                    INSERT INTO analyst_recommendations
                        (symbol, period, strong_buy, buy, hold, sell, strong_sell, updated_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                    ON CONFLICT(symbol, period) DO UPDATE SET
                        strong_buy = excluded.strong_buy,
                        buy = excluded.buy,
                        hold = excluded.hold,
                        sell = excluded.sell,
                        strong_sell = excluded.strong_sell,
                        updated_at = excluded.updated_at
                    "#,
                )?;
                for row in &rows {
                    stmt.execute(params![
                        row.symbol,
                        row.period,
                        row.strong_buy,
                        row.buy,
                        row.hold,
                        row.sell,
                        row.strong_sell,
                        row.updated_at,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_analyst_recommendations(
        &self,
        symbol: &str,
        limit: i64,
    ) -> Result<Vec<AnalystRecommendationRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, period, strong_buy, buy, hold, sell, strong_sell, updated_at
                FROM analyst_recommendations
                WHERE symbol = ?1
                ORDER BY period DESC
                LIMIT ?2
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol, limit], |r| {
                    Ok(AnalystRecommendationRecord {
                        symbol: r.get(0)?,
                        period: r.get(1)?,
                        strong_buy: r.get(2)?,
                        buy: r.get(3)?,
                        hold: r.get(4)?,
                        sell: r.get(5)?,
                        strong_sell: r.get(6)?,
                        updated_at: r.get(7)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_earnings_records(&self, rows: &[EarningsRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            upsert_earnings_records_tx(&tx, &rows)?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn replace_upcoming_earnings_records(
        &self,
        symbol: &str,
        rows: &[EarningsRecord],
    ) -> Result<()> {
        let symbol = symbol.to_string();
        let rows = rows.to_vec();
        self.with_conn(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "DELETE FROM earnings_records WHERE symbol = ?1 AND record_type = 'upcoming'",
                params![symbol],
            )?;
            upsert_earnings_records_tx(&tx, &rows)?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn get_earnings_records(&self, symbol: &str) -> Result<Vec<EarningsRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(
                r#"
                SELECT symbol, period, record_type, quarter, year, actual_eps, estimate_eps,
                       surprise, surprise_pct, revenue_estimate, revenue_actual, hour, updated_at
                FROM earnings_records
                WHERE symbol = ?1
                ORDER BY period DESC
                "#,
            )?;
            let rows = stmt
                .query_map(params![symbol], |r| {
                    Ok(EarningsRecord {
                        symbol: r.get(0)?,
                        period: r.get(1)?,
                        record_type: r.get(2)?,
                        quarter: r.get(3)?,
                        year: r.get(4)?,
                        actual_eps: r.get(5)?,
                        estimate_eps: r.get(6)?,
                        surprise: r.get(7)?,
                        surprise_pct: r.get(8)?,
                        revenue_estimate: r.get(9)?,
                        revenue_actual: r.get(10)?,
                        hour: r.get(11)?,
                        updated_at: r.get(12)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
    }

    pub async fn upsert_market_quote(&self, q: &MarketQuoteRecord) -> Result<()> {
        let q = q.clone();
        self.with_conn(move |conn| {
            conn.execute(
                r#"
                INSERT INTO market_quotes
                    (symbol, source, price, change, change_pct, high, low, open, prev_close, quote_ts, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                ON CONFLICT(symbol) DO UPDATE SET
                    source = excluded.source,
                    price = excluded.price,
                    change = excluded.change,
                    change_pct = excluded.change_pct,
                    high = excluded.high,
                    low = excluded.low,
                    open = excluded.open,
                    prev_close = excluded.prev_close,
                    quote_ts = excluded.quote_ts,
                    updated_at = excluded.updated_at
                "#,
                params![
                    q.symbol,
                    q.source,
                    q.price,
                    q.change,
                    q.change_pct,
                    q.high,
                    q.low,
                    q.open,
                    q.prev_close,
                    q.quote_ts,
                    q.updated_at,
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn get_market_quote(&self, symbol: &str) -> Result<Option<MarketQuoteRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                r#"
                SELECT symbol, source, price, change, change_pct, high, low, open, prev_close, quote_ts, updated_at
                FROM market_quotes
                WHERE symbol = ?1
                "#,
                params![symbol],
                |r| {
                    Ok(MarketQuoteRecord {
                        symbol: r.get(0)?,
                        source: r.get(1)?,
                        price: r.get(2)?,
                        change: r.get(3)?,
                        change_pct: r.get(4)?,
                        high: r.get(5)?,
                        low: r.get(6)?,
                        open: r.get(7)?,
                        prev_close: r.get(8)?,
                        quote_ts: r.get(9)?,
                        updated_at: r.get(10)?,
                    })
                },
            )
            .optional()
        })
        .await
    }
}

fn upsert_earnings_records_tx(
    tx: &rusqlite::Transaction<'_>,
    rows: &[EarningsRecord],
) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare(
        r#"
        INSERT INTO earnings_records
            (symbol, period, record_type, quarter, year, actual_eps, estimate_eps, surprise, surprise_pct, revenue_estimate, revenue_actual, hour, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
        ON CONFLICT(symbol, period, record_type) DO UPDATE SET
            quarter = COALESCE(excluded.quarter, earnings_records.quarter),
            year = COALESCE(excluded.year, earnings_records.year),
            actual_eps = COALESCE(excluded.actual_eps, earnings_records.actual_eps),
            estimate_eps = COALESCE(excluded.estimate_eps, earnings_records.estimate_eps),
            surprise = COALESCE(excluded.surprise, earnings_records.surprise),
            surprise_pct = COALESCE(excluded.surprise_pct, earnings_records.surprise_pct),
            revenue_estimate = COALESCE(excluded.revenue_estimate, earnings_records.revenue_estimate),
            revenue_actual = COALESCE(excluded.revenue_actual, earnings_records.revenue_actual),
            hour = COALESCE(excluded.hour, earnings_records.hour),
            updated_at = excluded.updated_at
        "#,
    )?;
    for row in rows {
        stmt.execute(params![
            row.symbol,
            row.period,
            row.record_type,
            row.quarter,
            row.year,
            row.actual_eps,
            row.estimate_eps,
            row.surprise,
            row.surprise_pct,
            row.revenue_estimate,
            row.revenue_actual,
            row.hour,
            row.updated_at,
        ])?;
    }
    Ok(())
}
