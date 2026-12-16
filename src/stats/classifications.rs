use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "5-bucket historical percentile band.")]
pub enum PercentileBand {
    BottomDecile,
    BottomQuintile,
    Neutral,
    TopQuintile,
    TopDecile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Pre-classified semantic display tone for renderers.")]
pub enum SignalTone {
    Positive,
    Warning,
    Danger,
    Muted,
    Plain,
    Symbol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Sell-side analyst consensus crowding classification.")]
pub enum AnalystCrowding {
    CrowdedBuy,
    CrowdedSellHold,
    Neutral,
    #[default]
    Unrated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Discretionary insider activity regime classification.")]
pub enum InsiderRegime {
    NetBuying,
    ClusteredSelling,
    Mixed,
    #[default]
    Quiet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Dilution trajectory band based on headline share CAGR.")]
pub enum DilutionBand {
    Shrinking,
    #[default]
    Neutral,
    ChronicDilution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Sloan accrual quality band.")]
pub enum AccrualBand {
    #[default]
    Normal,
    Elevated,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Beneish M-Score earnings-manipulation zone.")]
pub enum BeneishZone {
    Clean,
    GreyZone,
    ManipulationWindow,
    #[default]
    Incomplete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Reverse-DCF expectations gap stance.")]
pub enum ExpectationsStance {
    AccelerationPriced,
    DecelerationPriced,
    #[default]
    Neutral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Dominant market-implied Fed meeting outcome.")]
pub enum FedDominantOutcome {
    Cut,
    Hold,
    Hike,
    #[default]
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Aggregate data-hygiene readiness state.")]
pub enum DataReadiness {
    Ready,
    #[default]
    Partial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Watchlist triage bucket for weekly redline review.")]
pub enum TriageBucket {
    ActionReviewRequired,
    #[default]
    QuietThesisIntact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Display unit for snapshot diff metric moves.")]
pub enum MetricUnit {
    Usd,
    Pct,
    Ratio,
    ZScore,
    ProbabilityPct,
    #[default]
    Raw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Orthogonal valuation tier derived from multi-metric multiples.")]
pub enum ValuationState {
    Cheap,
    Neutral,
    Rich,
    #[default]
    Unobservable,
}

impl ValuationState {
    pub const ALL: &'static [Self] = &[Self::Cheap, Self::Neutral, Self::Rich, Self::Unobservable];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cheap => "cheap",
            Self::Neutral => "neutral",
            Self::Rich => "rich",
            Self::Unobservable => "unobservable",
        }
    }
}

impl std::fmt::Display for ValuationState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Orthogonal crowd-attention tier derived strictly from baseline-relative 90d telemetry."
)]
pub enum CrowdState {
    Elevated,
    Baseline,
    Cooling,
    #[default]
    Unconfirmed,
}

impl CrowdState {
    pub const ALL: &'static [Self] = &[
        Self::Elevated,
        Self::Baseline,
        Self::Cooling,
        Self::Unconfirmed,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Elevated => "elevated",
            Self::Baseline => "baseline",
            Self::Cooling => "cooling",
            Self::Unconfirmed => "unconfirmed",
        }
    }
}

impl std::fmt::Display for CrowdState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Deterministic dossier confidence ceiling.")]
pub enum ConfidenceCap {
    Low,
    Moderate,
    High,
}

impl ConfidenceCap {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Moderate => "moderate",
            Self::High => "high",
        }
    }
}

impl std::fmt::Display for ConfidenceCap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ConfidenceCap {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" => Ok(Self::Low),
            "moderate" => Ok(Self::Moderate),
            "high" => Ok(Self::High),
            other => Err(format!("unknown confidence cap '{other}'")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Orthogonal contrarian regime synthesis across valuation, crowd attention, and forensic disconfirmation."
)]
pub enum ContrarianRegime {
    ContrarianNeglect,
    CrowdedContestedCompounder,
    ContestedCompounder,
    CrowdedValueTrap,
    ValueTrap,
    CrowdedRichDivergence,
    RichMultipleDivergence,
    FundamentalDeterioration,
}

impl ContrarianRegime {
    pub const ALL: &'static [Self] = &[
        Self::ContrarianNeglect,
        Self::CrowdedContestedCompounder,
        Self::ContestedCompounder,
        Self::CrowdedValueTrap,
        Self::ValueTrap,
        Self::CrowdedRichDivergence,
        Self::RichMultipleDivergence,
        Self::FundamentalDeterioration,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ContrarianNeglect => "contrarian_neglect",
            Self::CrowdedContestedCompounder => "crowded_contested_compounder",
            Self::ContestedCompounder => "contested_compounder",
            Self::CrowdedValueTrap => "crowded_value_trap",
            Self::ValueTrap => "value_trap",
            Self::CrowdedRichDivergence => "crowded_rich_divergence",
            Self::RichMultipleDivergence => "rich_multiple_divergence",
            Self::FundamentalDeterioration => "fundamental_deterioration",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Conviction tier for ContrarianNeglect based on 30-day discretionary insider buying."
)]
pub enum ContrarianConvictionTier {
    Standard,
    Elevated,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Deterministic orthogonal assessment across ValuationState, CrowdState, and ForensicGate."
)]
pub struct ContrarianRegimeAssessment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Active contrarian regime classification, if triggered.")]
    pub regime: Option<ContrarianRegime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Conviction tier for contrarian_neglect ('standard' or 'elevated' with 30-day discretionary insider buying)."
    )]
    pub conviction_tier: Option<ContrarianConvictionTier>,
    #[serde(default)]
    #[schemars(description = "Orthogonal valuation tier (cheap, neutral, rich, unobservable).")]
    pub valuation_state: ValuationState,
    #[serde(default)]
    #[schemars(
        description = "Orthogonal baseline-relative crowd tier (elevated, baseline, cooling, unconfirmed)."
    )]
    pub crowd_state: CrowdState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(description = "Exact typed forensic and disconfirmation triggers active.")]
    pub forensic_triggers: Vec<ForensicTrigger>,
    #[serde(default)]
    #[schemars(
        description = "True when dossier confidence_cap degraded or suppressed a higher-conviction regime label."
    )]
    pub confidence_capped: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(description = "Factual trigger codes explaining why the regime fired.")]
    pub reasons: Vec<String>,
}

impl ContrarianRegimeAssessment {
    /// Human-readable regime headline derived deterministically from the typed state.
    #[must_use]
    pub fn display_headline(&self) -> Option<String> {
        let regime = self.regime?;
        let text = match regime {
            ContrarianRegime::ContrarianNeglect => match self.conviction_tier {
                Some(ContrarianConvictionTier::Elevated) => {
                    "Contrarian neglect (elevated — discretionary insider buying)"
                }
                _ => "Contrarian neglect (standard)",
            },
            ContrarianRegime::CrowdedContestedCompounder => "Crowded contested compounder",
            ContrarianRegime::ContestedCompounder => "Contested compounder",
            ContrarianRegime::CrowdedValueTrap => "Crowded value trap",
            ContrarianRegime::ValueTrap => "Value trap",
            ContrarianRegime::CrowdedRichDivergence => "Crowded hype / fundamental divergence",
            ContrarianRegime::RichMultipleDivergence => "Rich multiple / fundamental divergence",
            ContrarianRegime::FundamentalDeterioration => {
                if self.valuation_state == ValuationState::Unobservable {
                    "Fundamental deterioration (valuation unconfirmed)"
                } else if self.crowd_state == CrowdState::Elevated && !self.confidence_capped {
                    "Crowded fundamental deterioration"
                } else {
                    "Fundamental deterioration"
                }
            }
        };
        Some(text.to_string())
    }

    /// Dynamic human-readable trigger labels derived solely from active `forensic_triggers`.
    #[must_use]
    pub fn dynamic_reason_labels(&self) -> Vec<&'static str> {
        self.forensic_triggers
            .iter()
            .map(|t| t.human_label())
            .collect()
    }
}

/// Exhaustive typed forensic & disconfirmation trigger emitted by accounting, filing, and flow checks.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Exhaustive typed forensic gate and disconfirmation trigger across accounting quality, SBC/FCF, dilution, refinancing, SEC filings, and positioning."
)]
pub enum ForensicTrigger {
    SloanAccrualsHigh,
    SloanAccrualsElevated,
    BeneishMManipulationWindow,
    BeneishMGreyZone,
    PiotroskiWeak,
    HighSbcBurn,
    #[serde(alias = "sbc_flips_fcf_negative", alias = "sbc_masked_cash_burn")]
    SbcTurnsPositiveFcfNegative,
    UnprofitableCashBurn,
    ChronicDilution,
    ArOutpacingRevenue,
    InventoryOutpacingRevenue,
    BuybackMirage,
    UncoveredPayout,
    RefinancingCliff,
    RefinancingStressed,
    #[serde(alias = "sec_acute_distress_shock")]
    AcuteAccountingOrDistressShock,
    #[serde(rename = "material_sec_debt_shock")]
    MaterialDebtShock,
    #[serde(
        rename = "filing_diff_distress_keywords",
        alias = "filing_diff_risk_keywords"
    )]
    SevereFilingDistressKeywords,
    #[serde(rename = "filing_high_risk_churn")]
    FilingRiskChurn,
    #[serde(alias = "valuation_cheap_falling_estimates")]
    NegativeEpsRevisions,
    #[serde(rename = "discretionary_insider_selling_or_144_supply")]
    DiscretionaryInsiderSelling,
}

impl ForensicTrigger {
    pub const ALL: &'static [Self] = &[
        Self::SloanAccrualsHigh,
        Self::SloanAccrualsElevated,
        Self::BeneishMManipulationWindow,
        Self::BeneishMGreyZone,
        Self::PiotroskiWeak,
        Self::HighSbcBurn,
        Self::SbcTurnsPositiveFcfNegative,
        Self::UnprofitableCashBurn,
        Self::ChronicDilution,
        Self::ArOutpacingRevenue,
        Self::InventoryOutpacingRevenue,
        Self::BuybackMirage,
        Self::UncoveredPayout,
        Self::RefinancingCliff,
        Self::RefinancingStressed,
        Self::AcuteAccountingOrDistressShock,
        Self::MaterialDebtShock,
        Self::SevereFilingDistressKeywords,
        Self::FilingRiskChurn,
        Self::NegativeEpsRevisions,
        Self::DiscretionaryInsiderSelling,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SloanAccrualsHigh => "sloan_accruals_high",
            Self::SloanAccrualsElevated => "sloan_accruals_elevated",
            Self::BeneishMManipulationWindow => "beneish_m_manipulation_window",
            Self::BeneishMGreyZone => "beneish_m_grey_zone",
            Self::PiotroskiWeak => "piotroski_weak",
            Self::HighSbcBurn => "high_sbc_burn",
            Self::SbcTurnsPositiveFcfNegative => "sbc_turns_positive_fcf_negative",
            Self::UnprofitableCashBurn => "unprofitable_cash_burn",
            Self::ChronicDilution => "chronic_dilution",
            Self::ArOutpacingRevenue => "ar_outpacing_revenue",
            Self::InventoryOutpacingRevenue => "inventory_outpacing_revenue",
            Self::BuybackMirage => "buyback_mirage",
            Self::UncoveredPayout => "uncovered_payout",
            Self::RefinancingCliff => "refinancing_cliff",
            Self::RefinancingStressed => "refinancing_stressed",
            Self::AcuteAccountingOrDistressShock => "acute_accounting_or_distress_shock",
            Self::MaterialDebtShock => "material_sec_debt_shock",
            Self::SevereFilingDistressKeywords => "filing_diff_distress_keywords",
            Self::FilingRiskChurn => "filing_high_risk_churn",
            Self::NegativeEpsRevisions => "negative_eps_revisions",
            Self::DiscretionaryInsiderSelling => "discretionary_insider_selling_or_144_supply",
        }
    }

    #[must_use]
    pub const fn human_label(self) -> &'static str {
        match self {
            Self::SloanAccrualsHigh => "high positive accruals",
            Self::SloanAccrualsElevated => "elevated positive accruals",
            Self::BeneishMManipulationWindow => "Beneish M-score manipulation flag",
            Self::BeneishMGreyZone => "Beneish M-score grey zone",
            Self::PiotroskiWeak => "weak Piotroski F-score",
            Self::HighSbcBurn => "high SBC burn",
            Self::SbcTurnsPositiveFcfNegative => "SBC flips FCF negative",
            Self::UnprofitableCashBurn => "unprofitable cash burn",
            Self::ChronicDilution => "chronic share dilution",
            Self::ArOutpacingRevenue => "receivables outpacing revenue",
            Self::InventoryOutpacingRevenue => "inventory outpacing revenue",
            Self::BuybackMirage => "buyback mirage",
            Self::UncoveredPayout => "uncovered dividend payout",
            Self::RefinancingCliff => "near-term refinancing cliff",
            Self::RefinancingStressed => "stressed refinancing coverage",
            Self::AcuteAccountingOrDistressShock => "acute SEC accounting/distress shock",
            Self::MaterialDebtShock => "material SEC debt obligation",
            Self::SevereFilingDistressKeywords => "severe filing distress disclosure",
            Self::FilingRiskChurn => "elevated filing risk churn",
            Self::NegativeEpsRevisions => "falling EPS revisions",
            Self::DiscretionaryInsiderSelling => "discretionary insider selling",
        }
    }

    #[must_use]
    pub const fn is_hard_gate(self) -> bool {
        !matches!(
            self,
            Self::SloanAccrualsElevated
                | Self::BeneishMGreyZone
                | Self::FilingRiskChurn
                | Self::NegativeEpsRevisions
                | Self::DiscretionaryInsiderSelling
        )
    }

    #[must_use]
    pub const fn is_quantitative(self) -> bool {
        !matches!(
            self,
            Self::SevereFilingDistressKeywords
                | Self::FilingRiskChurn
                | Self::NegativeEpsRevisions
                | Self::DiscretionaryInsiderSelling
        )
    }
}

impl std::fmt::Display for ForensicTrigger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ForensicTrigger {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "sloan_accruals_high" => Ok(Self::SloanAccrualsHigh),
            "sloan_accruals_elevated" => Ok(Self::SloanAccrualsElevated),
            "beneish_m_manipulation_window" => Ok(Self::BeneishMManipulationWindow),
            "beneish_m_grey_zone" => Ok(Self::BeneishMGreyZone),
            "piotroski_weak" => Ok(Self::PiotroskiWeak),
            "high_sbc_burn" => Ok(Self::HighSbcBurn),
            "sbc_turns_positive_fcf_negative"
            | "sbc_flips_fcf_negative"
            | "sbc_masked_cash_burn" => Ok(Self::SbcTurnsPositiveFcfNegative),
            "unprofitable_cash_burn" => Ok(Self::UnprofitableCashBurn),
            "chronic_dilution" => Ok(Self::ChronicDilution),
            "ar_outpacing_revenue" => Ok(Self::ArOutpacingRevenue),
            "inventory_outpacing_revenue" => Ok(Self::InventoryOutpacingRevenue),
            "buyback_mirage" => Ok(Self::BuybackMirage),
            "uncovered_payout" => Ok(Self::UncoveredPayout),
            "refinancing_cliff" => Ok(Self::RefinancingCliff),
            "refinancing_stressed" => Ok(Self::RefinancingStressed),
            "acute_accounting_or_distress_shock" | "sec_acute_distress_shock" => {
                Ok(Self::AcuteAccountingOrDistressShock)
            }
            "material_sec_debt_shock" => Ok(Self::MaterialDebtShock),
            "filing_diff_distress_keywords" | "filing_diff_risk_keywords" => {
                Ok(Self::SevereFilingDistressKeywords)
            }
            "filing_high_risk_churn" => Ok(Self::FilingRiskChurn),
            "negative_eps_revisions" | "valuation_cheap_falling_estimates" => {
                Ok(Self::NegativeEpsRevisions)
            }
            "discretionary_insider_selling_or_144_supply" => Ok(Self::DiscretionaryInsiderSelling),
            other => Err(format!("unknown forensic trigger '{other}'")),
        }
    }
}

/// Classifies a 0..=100 percentile into decile/quintile bands.
#[must_use]
pub fn classify_percentile_band(p: Option<f64>) -> Option<PercentileBand> {
    let p = p.filter(|v| v.is_finite())?;
    Some(if p <= 10.0 {
        PercentileBand::BottomDecile
    } else if p <= 20.0 {
        PercentileBand::BottomQuintile
    } else if p >= 90.0 {
        PercentileBand::TopDecile
    } else if p >= 80.0 {
        PercentileBand::TopQuintile
    } else {
        PercentileBand::Neutral
    })
}

/// Classifies a signed delta into Positive / Danger / Muted.
#[must_use]
pub fn classify_signed_tone(v: Option<f64>) -> SignalTone {
    match v.filter(|x| x.is_finite()) {
        Some(x) if x > 0.0 => SignalTone::Positive,
        Some(x) if x < 0.0 => SignalTone::Danger,
        _ => SignalTone::Muted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forensic_trigger_serde_rejects_unknown_and_legacy_typo_strings() {
        for &flag in ForensicTrigger::ALL {
            let serialized = serde_json::to_string(&flag).unwrap();
            assert_eq!(serialized, format!("\"{}\"", flag.as_str()));
            let parsed: ForensicTrigger = serde_json::from_str(&serialized).unwrap();
            assert_eq!(parsed, flag);
            assert_eq!(flag.as_str().parse::<ForensicTrigger>().unwrap(), flag);
        }
        assert!(serde_json::from_str::<ForensicTrigger>("\"shrine_dilution\"").is_err());
        assert!(serde_json::from_str::<ForensicTrigger>("\"unknown_gate_flag\"").is_err());
        assert!("shrine_dilution".parse::<ForensicTrigger>().is_err());
    }
}
