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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Mutually exclusive contrarian regime synthesis distinguishing intact neglect from crowded value traps."
)]
pub enum ContrarianRegime {
    ContrarianNeglect,
    CrowdedValueTrap,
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
#[schemars(description = "Deterministic assessment of ContrarianNeglect vs CrowdedValueTrap.")]
pub struct ContrarianRegimeAssessment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Active contrarian regime classification, if triggered.")]
    pub regime: Option<ContrarianRegime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Conviction tier for contrarian_neglect ('standard' or 'elevated' with 30-day discretionary insider buying)."
    )]
    pub conviction_tier: Option<ContrarianConvictionTier>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(description = "Factual triggers explaining why the contrarian regime fired.")]
    pub reasons: Vec<String>,
}

/// Exhaustive typed value-trap gate signal emitted by forensic & filing-diff analysis.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Exhaustive typed value-trap gate signal across accounting forensics, dilution, refinancing, and material filing risk diffs."
)]
pub enum ValueTrapFlag {
    SloanAccrualsHigh,
    SloanAccrualsElevated,
    BeneishMManipulationWindow,
    BeneishMGreyZone,
    PiotroskiWeak,
    HighSbcBurn,
    ChronicDilution,
    ArOutpacingRevenue,
    InventoryOutpacingRevenue,
    ValuationCheapFallingEstimates,
    BuybackMirage,
    UncoveredPayout,
    RefinancingCliff,
    SbcTurnsPositiveFcfNegative,
    RefinancingStressed,
    FilingDiffRiskKeywords,
    FilingHighRiskChurn,
    SecAcuteDistressShock,
}

impl ValueTrapFlag {
    pub const ALL: &'static [Self] = &[
        Self::SloanAccrualsHigh,
        Self::SloanAccrualsElevated,
        Self::BeneishMManipulationWindow,
        Self::BeneishMGreyZone,
        Self::PiotroskiWeak,
        Self::HighSbcBurn,
        Self::ChronicDilution,
        Self::ArOutpacingRevenue,
        Self::InventoryOutpacingRevenue,
        Self::ValuationCheapFallingEstimates,
        Self::BuybackMirage,
        Self::UncoveredPayout,
        Self::RefinancingCliff,
        Self::SbcTurnsPositiveFcfNegative,
        Self::RefinancingStressed,
        Self::FilingDiffRiskKeywords,
        Self::FilingHighRiskChurn,
        Self::SecAcuteDistressShock,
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
            Self::ChronicDilution => "chronic_dilution",
            Self::ArOutpacingRevenue => "ar_outpacing_revenue",
            Self::InventoryOutpacingRevenue => "inventory_outpacing_revenue",
            Self::ValuationCheapFallingEstimates => "valuation_cheap_falling_estimates",
            Self::BuybackMirage => "buyback_mirage",
            Self::UncoveredPayout => "uncovered_payout",
            Self::RefinancingCliff => "refinancing_cliff",
            Self::SbcTurnsPositiveFcfNegative => "sbc_turns_positive_fcf_negative",
            Self::RefinancingStressed => "refinancing_stressed",
            Self::FilingDiffRiskKeywords => "filing_diff_risk_keywords",
            Self::FilingHighRiskChurn => "filing_high_risk_churn",
            Self::SecAcuteDistressShock => "sec_acute_distress_shock",
        }
    }

    #[must_use]
    pub const fn is_hard_gate(self) -> bool {
        !matches!(
            self,
            Self::SloanAccrualsElevated | Self::BeneishMGreyZone | Self::FilingHighRiskChurn
        )
    }
}

impl std::fmt::Display for ValueTrapFlag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ValueTrapFlag {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "sloan_accruals_high" => Ok(Self::SloanAccrualsHigh),
            "sloan_accruals_elevated" => Ok(Self::SloanAccrualsElevated),
            "beneish_m_manipulation_window" => Ok(Self::BeneishMManipulationWindow),
            "beneish_m_grey_zone" => Ok(Self::BeneishMGreyZone),
            "piotroski_weak" => Ok(Self::PiotroskiWeak),
            "high_sbc_burn" => Ok(Self::HighSbcBurn),
            "chronic_dilution" => Ok(Self::ChronicDilution),
            "ar_outpacing_revenue" => Ok(Self::ArOutpacingRevenue),
            "inventory_outpacing_revenue" => Ok(Self::InventoryOutpacingRevenue),
            "valuation_cheap_falling_estimates" => Ok(Self::ValuationCheapFallingEstimates),
            "buyback_mirage" => Ok(Self::BuybackMirage),
            "uncovered_payout" => Ok(Self::UncoveredPayout),
            "refinancing_cliff" => Ok(Self::RefinancingCliff),
            "sbc_turns_positive_fcf_negative" => Ok(Self::SbcTurnsPositiveFcfNegative),
            "refinancing_stressed" => Ok(Self::RefinancingStressed),
            "filing_diff_risk_keywords" => Ok(Self::FilingDiffRiskKeywords),
            "filing_high_risk_churn" => Ok(Self::FilingHighRiskChurn),
            "sec_acute_distress_shock" => Ok(Self::SecAcuteDistressShock),
            other => Err(format!("unknown value-trap gate flag '{other}'")),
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
    fn value_trap_flag_serde_rejects_unknown_and_legacy_typo_strings() {
        for &flag in ValueTrapFlag::ALL {
            let serialized = serde_json::to_string(&flag).unwrap();
            assert_eq!(serialized, format!("\"{}\"", flag.as_str()));
            let parsed: ValueTrapFlag = serde_json::from_str(&serialized).unwrap();
            assert_eq!(parsed, flag);
            assert_eq!(flag.as_str().parse::<ValueTrapFlag>().unwrap(), flag);
        }
        assert!(serde_json::from_str::<ValueTrapFlag>("\"shrine_dilution\"").is_err());
        assert!(serde_json::from_str::<ValueTrapFlag>("\"unknown_gate_flag\"").is_err());
        assert!("shrine_dilution".parse::<ValueTrapFlag>().is_err());
    }
}
