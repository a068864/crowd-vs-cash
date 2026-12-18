use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::db::Db;
use crate::error::Result;

use super::{
    AnalystRecommendationRecord, CompanyValuationRecord, EarningsRecord, EpsEstimateSnapshotRecord,
    EquityDailyPriceRecord, MarketQuoteRecord, SecXbrlQuarterRecord,
};

pub const EPS_SNAPSHOT_RETENTION_DAYS: i64 = 120;

pub(crate) fn replace_sec_xbrl_quarters_tx(
    tx: &Transaction<'_>,
    rows: &[SecXbrlQuarterRecord],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    tx.prepare_cached("DELETE FROM sec_xbrl_quarters WHERE symbol = ?1")?
        .execute(params![rows[0].symbol])?;
    upsert_sec_xbrl_quarters_tx(tx, rows)
}

fn resolve_effective_filed_date(row: &SecXbrlQuarterRecord) -> String {
    let eff = row.effective_filed_date.trim();
    if !eff.is_empty() {
        return eff.to_string();
    }
    row.first_filed_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            row.filed_date
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| row.period_end.trim())
        .to_string()
}

pub(crate) fn upsert_sec_xbrl_quarters_tx(
    tx: &Transaction<'_>,
    rows: &[SecXbrlQuarterRecord],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut clear_conflicting_fp = tx.prepare_cached(
        "DELETE FROM sec_xbrl_quarters
         WHERE symbol = ?1 AND period_end = ?2 AND fiscal_period != 'FY' AND fiscal_period != ?3
           AND effective_filed_date = ?4",
    )?;
    let mut stmt = tx.prepare_cached(
        r"
        INSERT INTO sec_xbrl_quarters
            (symbol, period_end, fiscal_period, effective_filed_date, form, revenue_usd, eps_diluted,
             operating_income_usd, da_usd, net_income_usd, ocf_usd, capex_usd, buybacks_usd,
             cash_st_inv_usd, total_debt_usd, short_term_debt_usd, equity_usd, basic_shares,
             diluted_shares, tax_expense_usd, pretax_income_usd,
             total_assets_usd, current_assets_usd, current_liabilities_usd,
             accounts_receivable_usd, inventory_usd, ppe_net_usd,
             goodwill_intangibles_usd, operating_lease_liability_usd, sbc_usd,
             interest_expense_usd, cogs_usd, sga_usd, total_liabilities_usd,
             dividends_paid_usd, acquisitions_usd,
             debt_repayment_usd, debt_issuance_usd, cash_change_usd,
             accession_no, fact_provenance_json, currency,
             filed_date, first_filed_date, updated_at, preferred_stock_usd, minority_interest_usd,
             repurchased_shares, commercial_paper_usd, real_estate_gain_on_sale_usd)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30,
                ?31, ?32, ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41, ?42, ?43, ?44, ?45, ?46,
                ?47, ?48, ?49, ?50)
        ON CONFLICT(symbol, period_end, fiscal_period, effective_filed_date) DO UPDATE SET
            form = excluded.form,
            revenue_usd = excluded.revenue_usd,
            eps_diluted = excluded.eps_diluted,
            operating_income_usd = excluded.operating_income_usd,
            da_usd = excluded.da_usd,
            net_income_usd = excluded.net_income_usd,
            ocf_usd = excluded.ocf_usd,
            capex_usd = excluded.capex_usd,
            buybacks_usd = excluded.buybacks_usd,
            cash_st_inv_usd = excluded.cash_st_inv_usd,
            total_debt_usd = excluded.total_debt_usd,
            short_term_debt_usd = excluded.short_term_debt_usd,
            equity_usd = excluded.equity_usd,
            basic_shares = excluded.basic_shares,
            diluted_shares = excluded.diluted_shares,
            tax_expense_usd = excluded.tax_expense_usd,
            pretax_income_usd = excluded.pretax_income_usd,
            total_assets_usd = excluded.total_assets_usd,
            current_assets_usd = excluded.current_assets_usd,
            current_liabilities_usd = excluded.current_liabilities_usd,
            accounts_receivable_usd = excluded.accounts_receivable_usd,
            inventory_usd = excluded.inventory_usd,
            ppe_net_usd = excluded.ppe_net_usd,
            goodwill_intangibles_usd = excluded.goodwill_intangibles_usd,
            operating_lease_liability_usd = excluded.operating_lease_liability_usd,
            sbc_usd = excluded.sbc_usd,
            interest_expense_usd = excluded.interest_expense_usd,
            cogs_usd = excluded.cogs_usd,
            sga_usd = excluded.sga_usd,
            total_liabilities_usd = excluded.total_liabilities_usd,
            dividends_paid_usd = excluded.dividends_paid_usd,
            acquisitions_usd = excluded.acquisitions_usd,
            debt_repayment_usd = excluded.debt_repayment_usd,
            debt_issuance_usd = excluded.debt_issuance_usd,
            cash_change_usd = excluded.cash_change_usd,
            preferred_stock_usd = excluded.preferred_stock_usd,
            minority_interest_usd = excluded.minority_interest_usd,
            repurchased_shares = excluded.repurchased_shares,
            commercial_paper_usd = excluded.commercial_paper_usd,
            real_estate_gain_on_sale_usd = excluded.real_estate_gain_on_sale_usd,
            accession_no = excluded.accession_no,
            fact_provenance_json = excluded.fact_provenance_json,
            currency = excluded.currency,
            filed_date = excluded.filed_date,
            first_filed_date = excluded.first_filed_date,
            updated_at = excluded.updated_at
        ",
    )?;
    for row in rows {
        let effective_filed_date = resolve_effective_filed_date(row);
        if row.fiscal_period != "FY" {
            clear_conflicting_fp.execute(params![
                row.symbol,
                row.period_end,
                row.fiscal_period,
                effective_filed_date
            ])?;
        }
        stmt.execute(params![
            row.symbol,
            row.period_end,
            row.fiscal_period,
            effective_filed_date,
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
            row.short_term_debt_usd,
            row.equity_usd,
            row.basic_shares,
            row.diluted_shares,
            row.tax_expense_usd,
            row.pretax_income_usd,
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
            row.first_filed_date,
            row.updated_at,
            row.preferred_stock_usd,
            row.minority_interest_usd,
            row.repurchased_shares,
            row.commercial_paper_usd,
            row.real_estate_gain_on_sale_usd,
        ])?;
    }
    Ok(())
}

pub(crate) fn get_sec_xbrl_quarters_conn(
    conn: &Connection,
    symbol: &str,
    limit: i64,
) -> rusqlite::Result<Vec<SecXbrlQuarterRecord>> {
    let mut stmt = conn.prepare_cached(
        r"
        SELECT symbol, period_end, fiscal_period, effective_filed_date, form, revenue_usd, eps_diluted,
               operating_income_usd, da_usd, net_income_usd, ocf_usd, capex_usd, buybacks_usd,
               cash_st_inv_usd, total_debt_usd, short_term_debt_usd, equity_usd, basic_shares,
               diluted_shares, tax_expense_usd, pretax_income_usd,
               total_assets_usd, current_assets_usd, current_liabilities_usd,
               accounts_receivable_usd, inventory_usd, ppe_net_usd,
               goodwill_intangibles_usd, operating_lease_liability_usd, sbc_usd,
               interest_expense_usd, cogs_usd, sga_usd, total_liabilities_usd,
               dividends_paid_usd, acquisitions_usd,
               debt_repayment_usd, debt_issuance_usd, cash_change_usd,
               accession_no, fact_provenance_json, currency,
               filed_date, first_filed_date, updated_at, preferred_stock_usd, minority_interest_usd,
               repurchased_shares, commercial_paper_usd, real_estate_gain_on_sale_usd
        FROM sec_xbrl_quarters
        WHERE symbol = ?1
        ORDER BY period_end DESC, fiscal_period DESC, effective_filed_date DESC
        LIMIT ?2
        ",
    )?;
    let rows = stmt
        .query_map(params![symbol, limit], |r| {
            Ok(SecXbrlQuarterRecord {
                symbol: r.get(0)?,
                period_end: r.get(1)?,
                fiscal_period: r.get(2)?,
                effective_filed_date: r.get(3)?,
                form: r.get(4)?,
                revenue_usd: r.get(5)?,
                eps_diluted: r.get(6)?,
                operating_income_usd: r.get(7)?,
                da_usd: r.get(8)?,
                net_income_usd: r.get(9)?,
                ocf_usd: r.get(10)?,
                capex_usd: r.get(11)?,
                buybacks_usd: r.get(12)?,
                cash_st_inv_usd: r.get(13)?,
                total_debt_usd: r.get(14)?,
                short_term_debt_usd: r.get(15)?,
                equity_usd: r.get(16)?,
                basic_shares: r.get(17)?,
                diluted_shares: r.get(18)?,
                tax_expense_usd: r.get(19)?,
                pretax_income_usd: r.get(20)?,
                total_assets_usd: r.get(21)?,
                current_assets_usd: r.get(22)?,
                current_liabilities_usd: r.get(23)?,
                accounts_receivable_usd: r.get(24)?,
                inventory_usd: r.get(25)?,
                ppe_net_usd: r.get(26)?,
                goodwill_intangibles_usd: r.get(27)?,
                operating_lease_liability_usd: r.get(28)?,
                sbc_usd: r.get(29)?,
                interest_expense_usd: r.get(30)?,
                cogs_usd: r.get(31)?,
                sga_usd: r.get(32)?,
                total_liabilities_usd: r.get(33)?,
                dividends_paid_usd: r.get(34)?,
                acquisitions_usd: r.get(35)?,
                debt_repayment_usd: r.get(36)?,
                debt_issuance_usd: r.get(37)?,
                cash_change_usd: r.get(38)?,
                accession_no: r.get(39)?,
                fact_provenance_json: r.get(40)?,
                currency: r.get(41)?,
                filed_date: r.get(42)?,
                first_filed_date: r.get(43)?,
                updated_at: r.get(44)?,
                preferred_stock_usd: r.get(45)?,
                minority_interest_usd: r.get(46)?,
                repurchased_shares: r.get(47)?,
                commercial_paper_usd: r.get(48)?,
                real_estate_gain_on_sale_usd: r.get(49)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub(crate) fn upsert_company_valuation_conn(
    conn: &Connection,
    rec: &CompanyValuationRecord,
) -> rusqlite::Result<()> {
    upsert_company_valuation_with_mode_conn(conn, rec, true)
}

pub(crate) fn upsert_company_valuation_with_mode_conn(
    conn: &Connection,
    rec: &CompanyValuationRecord,
    overwrite_multiples: bool,
) -> rusqlite::Result<()> {
    let sql = if overwrite_multiples {
        r"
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
            pe_ttm = excluded.pe_ttm,
            forward_pe = excluded.forward_pe,
            pb_annual = excluded.pb_annual,
            equity_p_fcf_ttm = excluded.equity_p_fcf_ttm,
            ev_to_ebitda_ttm = excluded.ev_to_ebitda_ttm,
            operating_margin_ttm_pct = excluded.operating_margin_ttm_pct,
            week_52_high = excluded.week_52_high,
            week_52_low = excluded.week_52_low,
            series_json = COALESCE(excluded.series_json, company_valuation_cache.series_json),
            updated_at = excluded.updated_at
        "
    } else {
        r"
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
        "
    };
    conn.prepare_cached(sql)?.execute(params![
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
    ])?;
    Ok(())
}

pub(crate) fn get_company_valuation_conn(
    conn: &Connection,
    symbol: &str,
) -> rusqlite::Result<Option<CompanyValuationRecord>> {
    conn.prepare_cached(
        r"
        SELECT symbol, source, currency, finnhub_industry, market_cap_usd, shares_outstanding,
               pe_ttm, forward_pe, pb_annual, equity_p_fcf_ttm, ev_to_ebitda_ttm,
               operating_margin_ttm_pct, week_52_high, week_52_low, series_json, updated_at
        FROM company_valuation_cache
        WHERE symbol = ?1
        ",
    )?
    .query_row(params![symbol], |r| {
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
    })
    .optional()
}

pub(crate) fn upsert_eps_estimate_snapshots_tx(
    tx: &Transaction<'_>,
    rows: &[EpsEstimateSnapshotRecord],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare_cached(
        r"
        INSERT INTO eps_estimate_snapshots
            (symbol, target_period, captured_date, eps_estimate, revenue_est)
        VALUES (?1, ?2, ?3, ?4, ?5)
        ON CONFLICT(symbol, target_period, captured_date) DO UPDATE SET
            eps_estimate = excluded.eps_estimate,
            revenue_est = COALESCE(excluded.revenue_est, eps_estimate_snapshots.revenue_est)
        ",
    )?;
    for row in rows {
        stmt.execute(params![
            row.symbol,
            row.target_period,
            row.captured_date,
            row.eps_estimate,
            row.revenue_est,
        ])?;
    }
    Ok(())
}

pub(crate) fn get_eps_estimate_snapshots_conn(
    conn: &Connection,
    symbol: &str,
    target_period: &str,
) -> rusqlite::Result<Vec<EpsEstimateSnapshotRecord>> {
    let mut stmt = conn.prepare_cached(
        r"
        SELECT symbol, target_period, captured_date, eps_estimate, revenue_est
        FROM eps_estimate_snapshots
        WHERE symbol = ?1 AND target_period = ?2
        ORDER BY captured_date ASC
        ",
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
}

pub(crate) fn get_latest_eps_estimate_target_period_conn(
    conn: &Connection,
    symbol: &str,
) -> rusqlite::Result<Option<String>> {
    use rusqlite::OptionalExtension;
    conn.prepare_cached(
        r"
        SELECT target_period
        FROM eps_estimate_snapshots
        WHERE symbol = ?1
        ORDER BY captured_date DESC,
                 CASE
                     WHEN target_period GLOB '[0-9][0-9][0-9][0-9]Q1' THEN substr(target_period, 1, 4) || '-03-31'
                     WHEN target_period GLOB '[0-9][0-9][0-9][0-9]Q2' THEN substr(target_period, 1, 4) || '-06-30'
                     WHEN target_period GLOB '[0-9][0-9][0-9][0-9]Q3' THEN substr(target_period, 1, 4) || '-09-30'
                     WHEN target_period GLOB '[0-9][0-9][0-9][0-9]Q4' THEN substr(target_period, 1, 4) || '-12-31'
                     WHEN target_period GLOB 'FY[0-9][0-9][0-9][0-9]' THEN substr(target_period, 3, 4) || '-12-31'
                     ELSE target_period
                 END ASC,
                 CASE WHEN target_period GLOB '[0-9][0-9][0-9][0-9]Q[1-4]' THEN 0 ELSE 1 END ASC,
                 target_period ASC
        LIMIT 1
        ",
    )?
    .query_row(params![symbol], |r| r.get(0))
    .optional()
}

pub(crate) fn prune_old_eps_snapshots_conn(
    conn: &Connection,
    before_date: &str,
) -> rusqlite::Result<usize> {
    conn.prepare_cached("DELETE FROM eps_estimate_snapshots WHERE captured_date < ?1")?
        .execute(params![before_date])
}

pub(crate) fn upsert_analyst_recommendations_tx(
    tx: &Transaction<'_>,
    rows: &[AnalystRecommendationRecord],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare_cached(
        r"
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
        ",
    )?;
    for row in rows {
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
    Ok(())
}

pub(crate) fn get_analyst_recommendations_conn(
    conn: &Connection,
    symbol: &str,
    limit: i64,
) -> rusqlite::Result<Vec<AnalystRecommendationRecord>> {
    let mut stmt = conn.prepare_cached(
        r"
        SELECT symbol, period, strong_buy, buy, hold, sell, strong_sell, updated_at
        FROM analyst_recommendations
        WHERE symbol = ?1
        ORDER BY period DESC
        LIMIT ?2
        ",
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
}

pub(crate) fn upsert_earnings_records_tx(
    tx: &Transaction<'_>,
    rows: &[EarningsRecord],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare_cached(
        r"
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
        ",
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

pub(crate) fn replace_upcoming_earnings_records_tx(
    tx: &Transaction<'_>,
    symbol: &str,
    rows: &[EarningsRecord],
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "DELETE FROM earnings_records WHERE symbol = ?1 AND record_type = 'upcoming'",
    )?
    .execute(params![symbol])?;
    upsert_earnings_records_tx(tx, rows)
}

pub(crate) fn get_earnings_records_conn(
    conn: &Connection,
    symbol: &str,
) -> rusqlite::Result<Vec<EarningsRecord>> {
    let mut stmt = conn.prepare_cached(
        r"
        SELECT symbol, period, record_type, quarter, year, actual_eps, estimate_eps,
               surprise, surprise_pct, revenue_estimate, revenue_actual, hour, updated_at
        FROM earnings_records
        WHERE symbol = ?1
        ORDER BY period DESC
        ",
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
}

pub(crate) fn upsert_market_quote_conn(
    conn: &Connection,
    q: &MarketQuoteRecord,
) -> rusqlite::Result<()> {
    conn.prepare_cached(
        r"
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
        ",
    )?
    .execute(params![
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
    ])?;
    Ok(())
}

pub(crate) fn get_market_quote_conn(
    conn: &Connection,
    symbol: &str,
) -> rusqlite::Result<Option<MarketQuoteRecord>> {
    conn.prepare_cached(
        r"
        SELECT symbol, source, price, change, change_pct, high, low, open, prev_close, quote_ts, updated_at
        FROM market_quotes
        WHERE symbol = ?1
        ",
    )?
    .query_row(params![symbol], |r| {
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
    })
    .optional()
}

pub(crate) fn replace_equity_daily_prices_tx(
    tx: &Transaction<'_>,
    symbol: &str,
    rows: &[EquityDailyPriceRecord],
) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    tx.prepare_cached("DELETE FROM equity_daily_prices WHERE symbol = ?1")?
        .execute(params![symbol])?;
    upsert_equity_daily_prices_tx(tx, rows)
}

pub(crate) fn upsert_equity_daily_prices_tx(
    tx: &Transaction<'_>,
    rows: &[EquityDailyPriceRecord],
) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare_cached(
        r"
        INSERT INTO equity_daily_prices (
            symbol, trade_date, close_usd, adj_close_usd, split_factor, source, updated_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        ON CONFLICT(symbol, trade_date) DO UPDATE SET
            close_usd = excluded.close_usd,
            adj_close_usd = excluded.adj_close_usd,
            split_factor = excluded.split_factor,
            source = excluded.source,
            updated_at = excluded.updated_at
        ",
    )?;
    for r in rows {
        stmt.execute(params![
            r.symbol,
            r.trade_date,
            r.close_usd,
            r.adj_close_usd,
            if r.split_factor.is_finite() && r.split_factor > 0.0 {
                r.split_factor
            } else {
                1.0
            },
            r.source,
            r.updated_at,
        ])?;
    }
    Ok(())
}

pub(crate) fn get_equity_daily_prices_conn(
    conn: &Connection,
    symbol: &str,
    limit: i64,
) -> rusqlite::Result<Vec<EquityDailyPriceRecord>> {
    let mut stmt = conn.prepare_cached(
        r"
        SELECT symbol, trade_date, close_usd, adj_close_usd, split_factor, source, updated_at
        FROM equity_daily_prices
        WHERE symbol = ?1
        ORDER BY trade_date DESC
        LIMIT ?2
        ",
    )?;
    let mut rows = stmt
        .query_map(params![symbol, limit], |r| {
            Ok(EquityDailyPriceRecord {
                symbol: r.get(0)?,
                trade_date: r.get(1)?,
                close_usd: r.get(2)?,
                adj_close_usd: r.get(3)?,
                split_factor: r.get(4)?,
                source: r.get(5)?,
                updated_at: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.reverse();
    Ok(rows)
}

impl Db {
    pub async fn upsert_sec_xbrl_quarters(&self, rows: &[SecXbrlQuarterRecord]) -> Result<()> {
        self.upsert_sec_xbrl_quarters_owned(rows.to_vec()).await
    }

    pub(crate) async fn upsert_sec_xbrl_quarters_owned(
        &self,
        rows: Vec<SecXbrlQuarterRecord>,
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        self.with_tx(move |tx| upsert_sec_xbrl_quarters_tx(tx, &rows))
            .await
    }

    pub(crate) async fn replace_sec_xbrl_quarters_owned(
        &self,
        rows: Vec<SecXbrlQuarterRecord>,
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        self.with_tx(move |tx| replace_sec_xbrl_quarters_tx(tx, &rows))
            .await
    }

    pub async fn get_sec_xbrl_quarters(
        &self,
        symbol: &str,
        limit: i64,
    ) -> Result<Vec<SecXbrlQuarterRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| get_sec_xbrl_quarters_conn(conn, &symbol, limit))
            .await
    }

    pub async fn upsert_company_valuation(&self, rec: &CompanyValuationRecord) -> Result<()> {
        let rec = rec.clone();
        self.with_conn(move |conn| upsert_company_valuation_conn(conn, &rec))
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
        self.with_tx(move |tx| upsert_eps_estimate_snapshots_tx(tx, &rows))
            .await
    }

    pub async fn get_eps_estimate_snapshots(
        &self,
        symbol: &str,
        target_period: &str,
    ) -> Result<Vec<EpsEstimateSnapshotRecord>> {
        let symbol = symbol.to_string();
        let target_period = target_period.to_string();
        self.with_conn(move |conn| get_eps_estimate_snapshots_conn(conn, &symbol, &target_period))
            .await
    }

    pub async fn prune_old_eps_snapshots(&self, before_date: &str) -> Result<usize> {
        let before_date = before_date.to_string();
        self.with_conn(move |conn| prune_old_eps_snapshots_conn(conn, &before_date))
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
        self.with_tx(move |tx| upsert_analyst_recommendations_tx(tx, &rows))
            .await
    }

    pub async fn upsert_earnings_records(&self, rows: &[EarningsRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_tx(move |tx| upsert_earnings_records_tx(tx, &rows))
            .await
    }

    pub async fn replace_upcoming_earnings_records(
        &self,
        symbol: &str,
        rows: &[EarningsRecord],
    ) -> Result<()> {
        let symbol = symbol.to_string();
        let rows = rows.to_vec();
        self.with_tx(move |tx| replace_upcoming_earnings_records_tx(tx, &symbol, &rows))
            .await
    }

    pub async fn get_earnings_records(&self, symbol: &str) -> Result<Vec<EarningsRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| get_earnings_records_conn(conn, &symbol))
            .await
    }

    pub async fn upsert_market_quote(&self, q: &MarketQuoteRecord) -> Result<()> {
        let q = q.clone();
        self.with_conn(move |conn| upsert_market_quote_conn(conn, &q))
            .await
    }

    pub async fn upsert_equity_daily_prices(&self, rows: &[EquityDailyPriceRecord]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let rows = rows.to_vec();
        self.with_tx(move |tx| upsert_equity_daily_prices_tx(tx, &rows))
            .await
    }

    pub async fn get_equity_daily_prices(
        &self,
        symbol: &str,
        limit: i64,
    ) -> Result<Vec<EquityDailyPriceRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| get_equity_daily_prices_conn(conn, &symbol, limit))
            .await
    }

    pub async fn get_market_quote(&self, symbol: &str) -> Result<Option<MarketQuoteRecord>> {
        let symbol = symbol.to_string();
        self.with_conn(move |conn| get_market_quote_conn(conn, &symbol))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_db() -> Db {
        Db::open_in_memory().await.expect("in-memory db")
    }

    fn price_row(
        symbol: &str,
        trade_date: &str,
        close: f64,
        split_factor: f64,
    ) -> EquityDailyPriceRecord {
        EquityDailyPriceRecord {
            symbol: symbol.to_string(),
            trade_date: trade_date.to_string(),
            close_usd: close,
            adj_close_usd: Some(close),
            split_factor,
            source: "yahoo".to_string(),
            updated_at: 1_766_000_000,
        }
    }

    fn eps_row(
        symbol: &str,
        target_period: &str,
        captured_date: &str,
        eps: f64,
    ) -> EpsEstimateSnapshotRecord {
        EpsEstimateSnapshotRecord {
            symbol: symbol.to_string(),
            target_period: target_period.to_string(),
            captured_date: captured_date.to_string(),
            eps_estimate: eps,
            revenue_est: None,
        }
    }

    #[tokio::test]
    async fn replace_equity_daily_prices_tx_noops_on_empty_and_replaces_stale_history_on_refresh() {
        let db = test_db().await;
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO tickers (symbol, name, added_at) VALUES ('NVDA', 'NVIDIA', 1), ('AAPL', 'Apple', 1)",
                [],
            )?;
            Ok(())
        })
        .await
        .expect("seed tickers");
        let initial = vec![
            price_row("NVDA", "2020-01-02", 240.0, 1.0),
            price_row("NVDA", "2024-06-10", 121.0, 10.0),
            price_row("AAPL", "2024-06-10", 195.0, 1.0),
        ];
        db.upsert_equity_daily_prices(&initial)
            .await
            .expect("seed prices");

        // Transient empty response must not wipe cached history.
        db.with_tx(|tx| replace_equity_daily_prices_tx(tx, "NVDA", &[]))
            .await
            .expect("empty replace should no-op");
        let after_empty = db.get_equity_daily_prices("NVDA", 10).await.expect("read");
        assert_eq!(after_empty.len(), 2);

        // Non-empty refresh atomically replaces stale pre-split rows for NVDA without touching AAPL.
        let refreshed = vec![price_row("NVDA", "2024-06-10", 121.0, 10.0)];
        db.with_tx(move |tx| replace_equity_daily_prices_tx(tx, "NVDA", &refreshed))
            .await
            .expect("non-empty replace");
        let nvda_after = db.get_equity_daily_prices("NVDA", 10).await.expect("read");
        assert_eq!(nvda_after.len(), 1);
        assert_eq!(nvda_after[0].trade_date, "2024-06-10");
        let aapl_after = db.get_equity_daily_prices("AAPL", 10).await.expect("read");
        assert_eq!(aapl_after.len(), 1);
    }

    #[tokio::test]
    async fn latest_eps_target_period_sorts_mixed_quarter_and_date_formats_chronologically() {
        let db = test_db().await;
        // Raw ASCII sort would put "2027-06-30" ('-' = 45) ahead of "2027Q1" ('Q' = 81).
        db.upsert_eps_estimate_snapshots(&[
            eps_row("NVDA", "2027-06-30", "2026-12-18", 1.15),
            eps_row("NVDA", "2027Q1", "2026-12-18", 1.05),
            eps_row("NVDA", "2027Q4", "2026-12-18", 1.35),
        ])
        .await
        .expect("seed mixed periods");
        let chosen = db
            .with_conn(|conn| get_latest_eps_estimate_target_period_conn(conn, "NVDA"))
            .await
            .expect("query");
        assert_eq!(chosen.as_deref(), Some("2027Q1"));

        // Earlier fallback date still wins over a later quarter.
        db.upsert_eps_estimate_snapshots(&[
            eps_row("MSFT", "2027-02-15", "2026-12-18", 3.10),
            eps_row("MSFT", "2027Q2", "2026-12-18", 3.40),
        ])
        .await
        .expect("seed msft");
        let msft_chosen = db
            .with_conn(|conn| get_latest_eps_estimate_target_period_conn(conn, "MSFT"))
            .await
            .expect("query");
        assert_eq!(msft_chosen.as_deref(), Some("2027-02-15"));

        // On an exact quarter-end date tie, prefer structured YYYYQn over raw YYYY-MM-DD.
        db.upsert_eps_estimate_snapshots(&[
            eps_row("AAPL", "2027-03-31", "2026-12-18", 2.00),
            eps_row("AAPL", "2027Q1", "2026-12-18", 2.05),
        ])
        .await
        .expect("seed aapl");
        let aapl_chosen = db
            .with_conn(|conn| get_latest_eps_estimate_target_period_conn(conn, "AAPL"))
            .await
            .expect("query");
        assert_eq!(aapl_chosen.as_deref(), Some("2027Q1"));
    }
}
