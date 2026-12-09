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
