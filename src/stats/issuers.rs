use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Explicit issuer classification derived from SEC SIC codes (submissions metadata).
/// Sector-sensitive metrics are typed against this enum so they structurally cannot be
/// computed for issuers where the accounting makes them meaningless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Issuer classification from SEC SIC code: general_corporate (default), bank_or_insurer (SIC 6000-6499), or reit (SIC 6798)."
)]
pub enum IssuerClass {
    #[default]
    GeneralCorporate,
    BankOrInsurer,
    Reit,
}

impl IssuerClass {
    /// Derives classification from a SEC `sic` code. Unknown/missing SIC resolves to
    /// `GeneralCorporate` (permissive default) rather than blocking computation.
    #[must_use]
    pub fn from_sic(sic: Option<&str>) -> Self {
        let Some(sic) = sic else {
            return Self::GeneralCorporate;
        };
        let Ok(code) = sic.trim().parse::<u16>() else {
            return Self::GeneralCorporate;
        };
        match code {
            // Banks/insurers (6000-6499) plus financial holding/investment/royalty trusts
            // (6712 bank holding companies, 6722 management investment offices/BDCs/CEFs,
            // 6726 unit investment trusts, 6770 blank checks/SPACs, 6792 oil royalty traders,
            // 6795 mineral royalty traders, 6799 non-operating investors n.e.c.).
            6000..=6499 | 6712 | 6722 | 6726 | 6770 | 6792 | 6795 | 6799 => Self::BankOrInsurer,
            // SIC 6798 is the canonical SEC REIT code. The historic 6500-6798
            // range over-captured non-REIT developers and dealers (e.g. 6552
            // land subdividers, 6510-6512 operators) and wrongly suppressed
            // FCF/ROIC/Piotroski for them.
            6798 => Self::Reit,
            _ => Self::GeneralCorporate,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::GeneralCorporate => "general_corporate",
            Self::BankOrInsurer => "bank_or_insurer",
            Self::Reit => "reit",
        }
    }

    #[must_use]
    pub fn from_label(label: &str) -> Option<Self> {
        match label.trim() {
            "general_corporate" => Some(Self::GeneralCorporate),
            "bank_or_insurer" => Some(Self::BankOrInsurer),
            "reit" => Some(Self::Reit),
            _ => None,
        }
    }
}

/// Returns `true` when operating lease liabilities represent a material financing
/// obligation (`>= 25%` of financial debt or `>= 10%` of total assets).
#[must_use]
pub fn is_retailer_leases(row: &crate::db::repo::SecXbrlQuarterRecord) -> bool {
    let Some(lease) = row
        .operating_lease_liability_usd
        .filter(|v| v.is_finite() && *v > 0.0)
    else {
        return false;
    };
    let debt_ratio = row
        .total_debt_usd
        .filter(|v| v.is_finite() && *v > 0.0)
        .is_some_and(|debt| (lease / debt) >= 0.25);
    let asset_ratio = row
        .total_assets_usd
        .filter(|v| v.is_finite() && *v > 0.0)
        .is_some_and(|assets| (lease / assets) >= 0.10);
    debt_ratio || asset_ratio
}

/// Compact audit-trail record attached to every derived fundamental/forensic/valuation
/// metric so each output number is verifiable against a specific SEC filing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Evidence trace for a derived metric: SEC accession, form type, filing date, period end, XBRL tags used, and the EDGAR archive URL."
)]
pub struct Provenance {
    #[schemars(description = "SEC accession number of the dominant source filing.")]
    pub accession_no: String,
    #[schemars(description = "Form type of the dominant source filing (10-K, 10-Q, ...).")]
    pub form: String,
    #[schemars(description = "ISO filing date of the dominant source filing.")]
    pub filed_date: String,
    #[schemars(description = "ISO period-end date of the dominant source period.")]
    pub period_end: String,
    #[schemars(description = "XBRL tags (taxonomy:concept) used as inputs.")]
    pub xbrl_tags: Vec<String>,
    #[schemars(
        description = "EDGAR archive URL for the source filing (may be empty when CIK unknown)."
    )]
    pub edgar_url: String,
}

impl Provenance {
    /// Merges several provenance records: keeps the latest filing as dominant and
    /// unions the tag list.
    #[must_use]
    pub fn merge(parts: &[Option<&Provenance>]) -> Option<Provenance> {
        let present: Vec<&Provenance> = parts.iter().flatten().copied().collect();
        let dominant = present.iter().copied().max_by(|a, b| {
            a.filed_date
                .cmp(&b.filed_date)
                .then(a.period_end.cmp(&b.period_end))
        })?;
        let mut tags: Vec<String> = Vec::new();
        for p in &present {
            for t in &p.xbrl_tags {
                if !tags.contains(t) {
                    tags.push(t.clone());
                }
            }
        }
        Some(Provenance {
            accession_no: dominant.accession_no.clone(),
            form: dominant.form.clone(),
            filed_date: dominant.filed_date.clone(),
            period_end: dominant.period_end.clone(),
            xbrl_tags: tags,
            edgar_url: dominant.edgar_url.clone(),
        })
    }
}

/// Typed wrapper that structurally separates computed values from inapplicability and
/// missing inputs. Missing facts are never coerced to `0.0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Sector-typed metric result: computed value with provenance, not-applicable for the issuer class, or unavailable with the missing input tags."
)]
#[serde(rename_all = "snake_case")]
pub enum MetricValue<T> {
    Computed {
        #[schemars(description = "Computed metric value.")]
        value: T,
        #[schemars(description = "XBRL provenance of the computed value.")]
        provenance: Option<Provenance>,
    },
    #[schemars(description = "Metric is meaningless for this issuer class.")]
    NotApplicable {
        #[schemars(description = "Why the metric does not apply to this issuer class.")]
        reason: String,
    },
    #[schemars(description = "Required source facts are missing.")]
    Unavailable {
        #[schemars(description = "Canonical XBRL tags of the missing inputs.")]
        missing_inputs: Vec<String>,
    },
}

impl<T> MetricValue<T> {
    pub fn computed(value: T, provenance: Option<Provenance>) -> Self {
        Self::Computed { value, provenance }
    }

    #[must_use]
    pub fn not_applicable(issuer: IssuerClass, metric: &str) -> Self {
        Self::NotApplicable {
            reason: format!("{metric} is not meaningful for {} issuers", issuer.as_str()),
        }
    }

    #[must_use]
    pub fn unavailable(missing: &[&str]) -> Self {
        Self::Unavailable {
            missing_inputs: missing.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    pub fn as_value(&self) -> Option<&T> {
        match self {
            Self::Computed { value, .. } => Some(value),
            _ => None,
        }
    }

    pub fn is_computed(&self) -> bool {
        matches!(self, Self::Computed { .. })
    }

    /// Typed explanation when a metric is `NotApplicable` or `Unavailable`.
    #[must_use]
    pub fn null_reason(&self, issuer: IssuerClass) -> Option<MetricNullReason> {
        match self {
            Self::Computed { .. } => None,
            Self::NotApplicable { reason } => {
                let low = reason.to_ascii_lowercase();
                if low.contains("interim") {
                    Some(MetricNullReason::NotApplicableInterim)
                } else if low.contains("insufficient")
                    || low.contains("missing 5y")
                    || low.contains("history")
                {
                    Some(MetricNullReason::InsufficientHistory {
                        detail: reason.clone(),
                    })
                } else if low.contains("bounds") || low.contains("solver") || low.contains("out of")
                {
                    Some(MetricNullReason::OutOfBounds {
                        detail: reason.clone(),
                    })
                } else if low.contains("not positive")
                    || low.contains("negative")
                    || low.contains("debt-free")
                    || low.contains("zero-debt")
                    || low.contains("zero debt")
                    || low.contains("unlevered")
                {
                    Some(MetricNullReason::NotApplicableNegativeBase {
                        detail: reason.clone(),
                    })
                } else {
                    Some(MetricNullReason::NotApplicableIssuerClass {
                        issuer_class: issuer,
                    })
                }
            }
            Self::Unavailable { missing_inputs } => Some(MetricNullReason::MissingXbrl {
                missing_inputs: missing_inputs.clone(),
            }),
        }
    }
}

/// Typed reason explaining why a fundamental or forensic metric is absent instead of a bare dash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[schemars(
    description = "Typed reason why a metric is unavailable or inapplicable (issuer class, interim-only history, negative base, or missing XBRL inputs)."
)]
pub enum MetricNullReason {
    /// Metric does not apply to this issuer classification (e.g. banks or REITs).
    NotApplicableIssuerClass {
        #[schemars(description = "Issuer classification for which the metric is inapplicable.")]
        issuer_class: IssuerClass,
    },
    /// Metric requires annual history and cannot be computed from interim-only filings.
    NotApplicableInterim,
    /// Metric denominator or base value is zero or negative.
    NotApplicableNegativeBase {
        #[schemars(
            description = "Human-readable explanation of the non-positive base or denominator."
        )]
        detail: String,
    },
    /// Insufficient annual history to compute a multi-year CAGR or spread.
    InsufficientHistory {
        #[schemars(
            description = "Human-readable explanation of available vs. required annual periods."
        )]
        detail: String,
    },
    /// Quantitative value exceeded solver or validity bounds.
    OutOfBounds {
        #[schemars(description = "Human-readable explanation of the out-of-bounds result.")]
        detail: String,
    },
    /// One or more required XBRL concepts were missing from EDGAR filings.
    MissingXbrl {
        #[schemars(
            description = "SEC XBRL taxonomy concepts or internal inputs missing from the filing set."
        )]
        missing_inputs: Vec<String>,
    },
}

impl MetricNullReason {
    #[must_use]
    pub fn short_label(&self) -> String {
        match self {
            Self::NotApplicableIssuerClass { issuer_class } => match issuer_class {
                IssuerClass::BankOrInsurer => "n/a (bank / insurer)".to_string(),
                IssuerClass::Reit => "n/a (REIT)".to_string(),
                IssuerClass::GeneralCorporate => "n/a (issuer class)".to_string(),
            },
            Self::NotApplicableInterim => "n/a (interim)".to_string(),
            Self::NotApplicableNegativeBase { detail }
            | Self::InsufficientHistory { detail }
            | Self::OutOfBounds { detail } => format!("n/a ({detail})"),
            Self::MissingXbrl { missing_inputs } => {
                if missing_inputs.is_empty() {
                    "missing XBRL".to_string()
                } else {
                    format!("missing XBRL ({})", missing_inputs.join(", "))
                }
            }
        }
    }
}
/// Period basis of TTM-labeled metrics: summed trailing four quarters, or the
/// latest annual FY row the code falls back to when the quarterly window is
/// incomplete. Surfaced so FY fallbacks are never silently presented as TTM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Period basis of TTM-labeled metrics: 'ttm_4q' (summed trailing four quarters) or 'latest_fy' (latest annual fallback)."
)]
pub enum PeriodBasis {
    #[serde(rename = "ttm_4q")]
    #[schemars(description = "Summed trailing four fiscal quarters.")]
    Ttm4Q,
    #[serde(rename = "latest_fy")]
    #[schemars(description = "Latest annual FY row (quarterly window incomplete).")]
    LatestFy,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sic_ranges_classify_banks_and_reits() {
        assert_eq!(
            IssuerClass::from_sic(Some("6022")),
            IssuerClass::BankOrInsurer
        );
        for code in ["6712", "6722", "6726", "6770", "6792", "6795", "6799"] {
            assert_eq!(
                IssuerClass::from_sic(Some(code)),
                IssuerClass::BankOrInsurer,
                "SIC {code} must route to BankOrInsurer"
            );
        }
        assert_eq!(IssuerClass::from_sic(Some("6798")), IssuerClass::Reit);
        // Non-REIT real-estate SICs are general corporates, not REITs.
        assert_eq!(
            IssuerClass::from_sic(Some("6552")),
            IssuerClass::GeneralCorporate
        );
        assert_eq!(
            IssuerClass::from_sic(Some("6510")),
            IssuerClass::GeneralCorporate
        );
        assert_eq!(
            IssuerClass::from_sic(Some("6800")),
            IssuerClass::GeneralCorporate
        );
        assert_eq!(
            IssuerClass::from_sic(Some("2836")),
            IssuerClass::GeneralCorporate
        );
        assert_eq!(
            IssuerClass::from_sic(Some("")),
            IssuerClass::GeneralCorporate
        );
        assert_eq!(IssuerClass::from_sic(None), IssuerClass::GeneralCorporate);
    }

    #[test]
    fn metric_value_never_coerces_missing_to_zero() {
        let v: MetricValue<f64> = MetricValue::unavailable(&["us-gaap:Assets"]);
        assert!(v.as_value().is_none());
        assert!(matches!(v, MetricValue::Unavailable { ref missing_inputs }
            if missing_inputs == &vec!["us-gaap:Assets".to_string()]));
    }

    #[test]
    fn provenance_merge_keeps_latest_and_unions_tags() {
        let a = Provenance {
            accession_no: "0001".into(),
            form: "10-K".into(),
            filed_date: "2023-02-10".into(),
            period_end: "2022-12-31".into(),
            xbrl_tags: vec!["us-gaap:Assets".into()],
            edgar_url: "u1".into(),
        };
        let b = Provenance {
            accession_no: "0002".into(),
            form: "10-K".into(),
            filed_date: "2024-02-10".into(),
            period_end: "2023-12-31".into(),
            xbrl_tags: vec!["us-gaap:Assets".into(), "us-gaap:NetIncomeLoss".into()],
            edgar_url: "u2".into(),
        };
        let merged = Provenance::merge(&[Some(&a), Some(&b)]).unwrap();
        assert_eq!(merged.accession_no, "0002");
        assert_eq!(merged.xbrl_tags.len(), 2);
        assert!(Provenance::merge(&[]).is_none());
    }
}
