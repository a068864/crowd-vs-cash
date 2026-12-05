use crate::db::repo::WikiSpikeAuditRecord;
use crate::stats::{MetricStatus, WikiSpikeContext, WikiStats};

/// Applies deterministic Wikipedia cultural/obituary filtering and cross-source financial
/// co-movement gating to a computed `WikiStats` struct.
pub fn apply_wiki_spike_filter(
    wiki: &mut WikiStats,
    audit: Option<&WikiSpikeAuditRecord>,
    has_financial_co_movement: bool,
) {
    if wiki.status != MetricStatus::Ok {
        return;
    }
    let is_spiking = wiki.percentile_90d.unwrap_or(0.0) >= 90.0
        || wiki.ratio_7d_to_90d_median.unwrap_or(0.0) >= 1.75;
    if !is_spiking {
        wiki.spike_context = Some(WikiSpikeContext::Normal);
        return;
    }

    if let Some(a) = audit {
        if a.is_non_company_page {
            wiki.slug_verified = false;
            wiki.status = MetricStatus::Suspect;
            wiki.percentile_90d = None;
            wiki.spike_context = Some(WikiSpikeContext::UnconfirmedCulturalOrBrand);
            wiki.reason = Some(format!(
                "Wikipedia article '{}' categorized as non-company/media/disambiguation page; override via manage_watchlist(action='update', wiki_slug=...) or `cvc watch add <SYMBOL> --wiki-slug <SLUG>`",
                a.slug
            ));
            return;
        }
        if a.is_obituary_or_bio && !has_financial_co_movement {
            wiki.spike_context = Some(WikiSpikeContext::ObituaryOrBiography);
            wiki.reason = Some(format!(
                "Wikipedia views spiked ({}x median) alongside obituary/biography context ({}) with no volume/price/news co-movement; wiki_attention_spike suppressed",
                wiki.ratio_7d_to_90d_median.unwrap_or(0.0),
                a.detail.as_deref().unwrap_or("obituary/biography")
            ));
            return;
        }
        if a.has_cultural_edits && !a.has_financial_edits && !has_financial_co_movement {
            wiki.spike_context = Some(WikiSpikeContext::UnconfirmedCulturalOrBrand);
            wiki.reason = Some(format!(
                "Wikipedia views spiked ({}x median) alongside cultural/main-page edits with no financial co-movement; wiki_attention_spike suppressed",
                wiki.ratio_7d_to_90d_median.unwrap_or(0.0)
            ));
            return;
        }
    }

    if !has_financial_co_movement {
        let has_fin_edits = audit.map(|a| a.has_financial_edits).unwrap_or(false);
        if !has_fin_edits {
            wiki.spike_context = Some(WikiSpikeContext::UnconfirmedCulturalOrBrand);
            wiki.reason = Some(format!(
                "Wikipedia views spiked ({}x median) without trading-volume, price-move, news-spike, 8-K, or earnings co-movement; wiki_attention_spike suppressed",
                wiki.ratio_7d_to_90d_median.unwrap_or(0.0)
            ));
            return;
        }
    }

    wiki.spike_context = Some(WikiSpikeContext::ConfirmedFinancial);
}
