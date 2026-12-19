use std::collections::HashMap;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::db::repo::{Form4TxClass, InsiderTxRecord};
use crate::sources::clean_snippet;

use super::parse_edgar_xml_f64;

#[derive(Debug, Clone)]
pub struct Form4ParseResult {
    pub issuer_matches: bool,
    pub transactions: Vec<InsiderTxRecord>,
}

#[derive(Debug, Clone, Default)]
struct ReportingOwner {
    cik: Option<String>,
    name: String,
    officer_title: String,
    is_director: bool,
    is_officer: bool,
    is_ten_pct: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Footnote10b51 {
    None,
    Affirmative,
    Negated,
}

pub(super) fn normalize_cik_10(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    let num: u64 = digits.parse().ok()?;
    if num == 0 {
        None
    } else {
        Some(format!("{num:010}"))
    }
}

/// Strict pure XML parser for SEC EDGAR Form 4 filings:
/// - Enforces `<issuerCik>` equality when `target_cik_padded` is provided
/// - Parses all `<reportingOwner>` blocks without overwriting CEO/director flags
/// - Links per-transaction `<footnoteId id="..."/>` (handling `Event::Empty` & `Event::Start`) to `<footnote id="...">`
/// - Guards against negated 10b5-1 disclaimers ("not pursuant to a 10b5-1 plan") and mixed-filing smearing
/// - Rejects `equitySwapInvolved` and direction mismatches (`P`↔`A`, `S`↔`D`)
/// - Captures direct/indirect ownership, `natureOfOwnership`, and `sharesOwnedFollowingTransaction`
#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "legacy Form 4 XML parser predating complexity ratchet"
)]
pub fn parse_form4_xml_strict(
    xml: &str,
    accession_no: &str,
    symbol: &str,
    target_cik_padded: Option<&str>,
    filing_date: &str,
    is_amendment: bool,
) -> Form4ParseResult {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut path: Vec<String> = Vec::new();
    let mut issuer_cik_raw = String::new();
    let mut aff_10b5_1: Option<bool> = None;

    let mut owners: Vec<ReportingOwner> = Vec::new();
    let mut cur_owner: Option<ReportingOwner> = None;

    let mut footnotes: HashMap<String, String> = HashMap::new();
    let mut cur_footnote_id: Option<String> = None;
    let mut cur_footnote_text = String::new();

    #[derive(Default)]
    struct RawTx {
        date: String,
        code: String,
        ad_code: String,
        equity_swap: bool,
        shares: Option<f64>,
        price: Option<f64>,
        post_tx_shares: Option<f64>,
        ownership_type: String,
        nature: Option<String>,
        footnote_ids: Vec<String>,
    }

    let mut raw_txs: Vec<RawTx> = Vec::new();
    let mut cur_tx: Option<RawTx> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "reportingOwner" {
                    cur_owner = Some(ReportingOwner::default());
                } else if tag == "nonDerivativeTransaction" {
                    cur_tx = Some(RawTx {
                        ownership_type: "D".to_string(),
                        ..Default::default()
                    });
                } else if tag == "footnote" {
                    cur_footnote_id = extract_xml_attr(&e, "id");
                    cur_footnote_text.clear();
                } else if tag == "footnoteId"
                    && let Some(tx) = cur_tx.as_mut()
                    && let Some(fid) = extract_xml_attr(&e, "id")
                    && !tx.footnote_ids.contains(&fid)
                {
                    tx.footnote_ids.push(fid);
                }
                path.push(tag);
            }
            Ok(Event::Empty(e)) => {
                // `quick-xml` emits self-closing `<footnoteId id="F1"/>` as Event::Empty!
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "footnoteId"
                    && let Some(tx) = cur_tx.as_mut()
                    && let Some(fid) = extract_xml_attr(&e, "id")
                    && !tx.footnote_ids.contains(&fid)
                {
                    tx.footnote_ids.push(fid);
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "reportingOwner" {
                    if let Some(owner) = cur_owner.take() {
                        owners.push(owner);
                    }
                } else if tag == "nonDerivativeTransaction" {
                    if let Some(tx) = cur_tx.take() {
                        raw_txs.push(tx);
                    }
                } else if tag == "footnote" {
                    if let Some(fid) = cur_footnote_id.take() {
                        footnotes.insert(fid, cur_footnote_text.trim().to_string());
                    }
                    cur_footnote_text.clear();
                }
                path.pop();
            }
            Ok(Event::Text(e)) => {
                let text = match e.unescape() {
                    Ok(t) => t.trim().to_string(),
                    Err(_) => String::new(),
                };
                if text.is_empty() {
                    buf.clear();
                    continue;
                }

                let tail = path.last().map_or("", std::string::String::as_str);
                let parent = if path.len() >= 2 {
                    path[path.len() - 2].as_str()
                } else {
                    ""
                };

                if cur_footnote_id.is_some() && tail == "footnote" {
                    if !cur_footnote_text.is_empty() {
                        cur_footnote_text.push(' ');
                    }
                    cur_footnote_text.push_str(&text);
                } else if tail == "issuerCik" && issuer_cik_raw.is_empty() {
                    issuer_cik_raw = text;
                } else if tail == "aff10b5One" {
                    if text == "1" || text.eq_ignore_ascii_case("true") {
                        aff_10b5_1 = Some(true);
                    } else if text == "0" || text.eq_ignore_ascii_case("false") {
                        aff_10b5_1 = Some(false);
                    }
                } else if let Some(owner) = cur_owner.as_mut() {
                    match tail {
                        "rptOwnerCik" if owner.cik.is_none() => owner.cik = normalize_cik_10(&text),
                        "rptOwnerName" if owner.name.is_empty() => owner.name = text,
                        "officerTitle" if owner.officer_title.is_empty() => {
                            owner.officer_title = text;
                        }
                        "isDirector" => {
                            owner.is_director = text == "1" || text.eq_ignore_ascii_case("true");
                        }
                        "isOfficer" => {
                            owner.is_officer = text == "1" || text.eq_ignore_ascii_case("true");
                        }
                        "isTenPercentOwner" => {
                            owner.is_ten_pct = text == "1" || text.eq_ignore_ascii_case("true");
                        }
                        _ => {}
                    }
                } else if let Some(tx) = cur_tx.as_mut() {
                    match tail {
                        "transactionCode" => tx.code = text,
                        "equitySwapInvolved" => {
                            tx.equity_swap = text == "1" || text.eq_ignore_ascii_case("true");
                        }
                        "value" => match parent {
                            "transactionDate" => tx.date = text,
                            "transactionShares" => {
                                tx.shares = parse_edgar_xml_f64(&text);
                            }
                            "transactionPricePerShare" => {
                                tx.price = parse_edgar_xml_f64(&text);
                            }
                            "transactionAcquiredDisposedCode" => {
                                tx.ad_code = text.to_uppercase();
                            }
                            "sharesOwnedFollowingTransaction" => {
                                tx.post_tx_shares = parse_edgar_xml_f64(&text);
                            }
                            "directOrIndirectOwnership" => {
                                let up = text.to_uppercase();
                                if up == "D" || up == "I" {
                                    tx.ownership_type = up;
                                }
                            }
                            "natureOfOwnership" => {
                                let c = clean_snippet(&text, 120);
                                if !c.is_empty() {
                                    tx.nature = Some(c);
                                }
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
            Ok(Event::CData(e)) => {
                let text = String::from_utf8_lossy(e.as_ref()).trim().to_string();
                if text.is_empty() {
                    buf.clear();
                    continue;
                }
                let tail = path.last().map_or("", std::string::String::as_str);
                let parent = if path.len() >= 2 {
                    path[path.len() - 2].as_str()
                } else {
                    ""
                };
                if cur_footnote_id.is_some() && tail == "footnote" {
                    if !cur_footnote_text.is_empty() {
                        cur_footnote_text.push(' ');
                    }
                    cur_footnote_text.push_str(&text);
                } else if let Some(owner) = cur_owner.as_mut() {
                    if tail == "rptOwnerName" && owner.name.is_empty() {
                        owner.name = text;
                    } else if tail == "officerTitle" && owner.officer_title.is_empty() {
                        owner.officer_title = text;
                    }
                } else if let Some(tx) = cur_tx.as_mut()
                    && tail == "value"
                    && parent == "natureOfOwnership"
                {
                    let c = clean_snippet(&text, 120);
                    if !c.is_empty() {
                        tx.nature = Some(c);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                tracing::warn!(accession = accession_no, error = %e, "stopping malformed Form 4 XML parse");
                break;
            }
            _ => {}
        }
        buf.clear();
    }

    let issuer_cik_padded = normalize_cik_10(&issuer_cik_raw);
    let issuer_matches = match target_cik_padded.and_then(normalize_cik_10) {
        Some(expected) => issuer_cik_padded.as_deref() == Some(expected.as_str()),
        None => true,
    };
    if !issuer_matches {
        return Form4ParseResult {
            issuer_matches: false,
            transactions: Vec::new(),
        };
    }

    // Aggregate reporting owners without letting trailing trusts/LPs overwrite CEO/director flags
    let any_officer = owners.iter().any(|o| o.is_officer);
    let any_director = owners.iter().any(|o| o.is_director);
    let any_ten_pct = owners.iter().any(|o| o.is_ten_pct);
    let is_corporate_insider = any_officer || any_director;

    let primary_owner = owners
        .iter()
        .find(|o| o.is_officer)
        .or_else(|| owners.iter().find(|o| o.is_director))
        .or_else(|| owners.first());

    let owner_name = primary_owner
        .map(|o| o.name.trim())
        .filter(|n| !n.is_empty())
        .unwrap_or("Unknown Insider")
        .to_string();
    let officer_title = owners
        .iter()
        .map(|o| o.officer_title.trim())
        .find(|t| !t.is_empty())
        .unwrap_or("");
    let insider_title = build_insider_title(officer_title, any_officer, any_director, any_ten_pct);
    let rpt_owner_cik = primary_owner.and_then(|o| o.cik.clone());

    // Pre-classify each footnote id once
    let fn_classes: HashMap<&str, Footnote10b51> = footnotes
        .iter()
        .map(|(id, txt)| (id.as_str(), classify_footnote_10b5_1(txt)))
        .collect();

    // Determine whether ANY transaction explicitly linked an affirmative 10b5-1 footnote
    // (if so, document-level `aff10b5One` should NOT smear onto unlinked discretionary lines!)
    let any_tx_explicit_10b5_1 = raw_txs.iter().any(|tx| {
        tx.footnote_ids
            .iter()
            .any(|fid| fn_classes.get(fid.as_str()) == Some(&Footnote10b51::Affirmative))
    });

    let mut out = Vec::new();
    let mut line_idx: i64 = 0;
    for tx in raw_txs {
        if tx.equity_swap {
            continue;
        }
        let code = tx.code.trim().to_uppercase();
        // Kept codes: P/S open-market trades plus the classification-bearing noise codes
        // (A award, M option exercise, F tax withholding, G gift, C conversion, I derivative, D disposition to issuer).
        if !matches!(
            code.as_str(),
            "P" | "S" | "A" | "M" | "F" | "G" | "C" | "I" | "D"
        ) {
            continue;
        }
        // Cross-check Acquired/Disposed direction when present
        if (code == "P" && tx.ad_code == "D") || (code == "S" && tx.ad_code == "A") {
            continue;
        }
        let Some(shares) = tx.shares.filter(|v| v.is_finite() && *v > 0.0) else {
            continue;
        };
        // P/S rows need a real market price for value signals; noise codes may report
        // zero/absent price (awards, conversions) and are kept with 0.0 value.
        let price = match code.as_str() {
            "P" | "S" => match tx.price {
                Some(p) if p.is_finite() && p > 0.0 => p,
                _ => continue,
            },
            _ => tx
                .price
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(0.0),
        };

        let has_negated_fn = tx
            .footnote_ids
            .iter()
            .any(|fid| fn_classes.get(fid.as_str()) == Some(&Footnote10b51::Negated));
        let has_affirm_fn = tx
            .footnote_ids
            .iter()
            .any(|fid| fn_classes.get(fid.as_str()) == Some(&Footnote10b51::Affirmative));

        let is_10b5_1 = if has_negated_fn {
            false
        } else if has_affirm_fn {
            true
        } else {
            aff_10b5_1 == Some(true) && !any_tx_explicit_10b5_1
        };

        let trimmed_tx_date = tx.date.trim();
        let trade_date = if trimmed_tx_date.is_empty() {
            filing_date.to_string()
        } else if let Some(prefix) = trimmed_tx_date.get(..10)
            && chrono::NaiveDate::parse_from_str(prefix, "%Y-%m-%d").is_ok()
        {
            prefix.to_string()
        } else {
            trimmed_tx_date.to_string()
        };
        let tx_class = Form4TxClass::classify(&code, is_10b5_1);

        out.push(InsiderTxRecord {
            accession_no: accession_no.to_string(),
            line_idx,
            symbol: symbol.to_uppercase(),
            filing_date: filing_date.to_string(),
            trade_date,
            insider_name: owner_name.clone(),
            insider_title: insider_title.clone(),
            tx_code: code.clone(),
            shares,
            price,
            usd_value: shares * price,
            is_10b5_1,
            aff_10b5_1,
            is_corporate_insider,
            is_officer: any_officer,
            is_ten_pct_owner: any_ten_pct,
            ownership_type: tx.ownership_type,
            nature_of_ownership: tx.nature,
            post_tx_shares: tx.post_tx_shares.filter(|v| v.is_finite() && *v >= 0.0),
            rpt_owner_cik: rpt_owner_cik.clone(),
            is_amendment,
            pre_tx_shares: tx
                .post_tx_shares
                .filter(|v| v.is_finite() && *v >= 0.0)
                .and_then(|post| match tx.ad_code.as_str() {
                    "D" => Some(post + shares),
                    "A" => (post + 1e-6 >= shares).then(|| (post - shares).max(0.0)),
                    _ => match code.as_str() {
                        "S" | "F" | "G" | "D" => Some(post + shares),
                        "P" | "A" | "M" => {
                            (post + 1e-6 >= shares).then(|| (post - shares).max(0.0))
                        }
                        _ => None,
                    },
                }),
            is_plan_flagged: is_10b5_1,
            is_footnote_10b5_1: has_affirm_fn,
            is_tax_withholding: code == "F",
            tx_class,
        });
        line_idx += 1;
    }

    Form4ParseResult {
        issuer_matches: true,
        transactions: out,
    }
}

fn extract_xml_attr(e: &quick_xml::events::BytesStart<'_>, attr_name: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        let k = String::from_utf8_lossy(attr.key.as_ref());
        if k.eq_ignore_ascii_case(attr_name) {
            let v = String::from_utf8_lossy(attr.value.as_ref())
                .trim()
                .to_string();
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

fn classify_footnote_10b5_1(text: &str) -> Footnote10b51 {
    let low = text
        .to_lowercase()
        .replace("10b-5(1)", "10b5-1")
        .replace("10b5(1)", "10b5-1");
    let Some(idx) = low.find("10b5-1") else {
        return Footnote10b51::None;
    };
    // Inspect up to 55 bytes preceding `10b5-1` for explicit plan-execution negation clauses.
    // Avoid bare `"no "`/`"not "`/`"does not "` which false-trigger on affirmative plan prose
    // ("had no discretion over timing", "cannot modify", "does not exercise control").
    let mut win_start = idx.saturating_sub(55);
    while win_start > 0 && !low.is_char_boundary(win_start) {
        win_start -= 1;
    }
    let window = &low[win_start..idx];
    let negation_phrases = [
        "not pursuant to",
        "not effected pursuant to",
        "not effected under",
        "not made pursuant to",
        "not made under",
        "not executed pursuant to",
        "not executed under",
        "not under a",
        "not under any",
        "not a rule ",
        "not a ",
        "not adopted under",
        "outside of a ",
        "outside a ",
        "outside ",
        "without a ",
        "without ",
        "non-10b5-1",
    ];
    let has_word_bounded = |hay: &str, phrase: &str| {
        hay.match_indices(phrase).any(|(pos, _)| {
            pos == 0
                || !hay[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric)
        })
    };
    if negation_phrases.iter().any(|p| has_word_bounded(window, p))
        || low.contains("non-10b5-1")
        || has_word_bounded(&low, "not a rule 10b5-1")
        || has_word_bounded(&low, "not pursuant to a rule 10b5-1")
        || has_word_bounded(&low, "not pursuant to a 10b5-1")
    {
        Footnote10b51::Negated
    } else {
        Footnote10b51::Affirmative
    }
}

/// Deduplicates Form `4/A` amendments (superseding older Form `4` rows by same owner)
/// and joint indirect filings (`ownership_type == "I"` sharing trade/shares/price/nature).
/// Joint-indirect dedup key: trade date, tx code, size, price, ownership and
/// owner CIK — owner identity keeps distinct insiders from collapsing.
type IndirectDedupKey = (String, String, i64, i64, String, Option<String>);

#[expect(
    clippy::cast_possible_truncation,
    reason = "intentional saturating round to i64 for Form 4 deduplication keys"
)]
fn rounded_key_i64(value: f64) -> i64 {
    value.round() as i64
}

#[must_use]
pub fn dedup_form4_transactions(mut txs: Vec<InsiderTxRecord>) -> Vec<InsiderTxRecord> {
    if txs.len() <= 1 {
        return txs;
    }

    // Pass 1: Sort amendments and latest filing dates first so 4/A supersedes original 4
    txs.sort_by(|a, b| {
        b.is_amendment
            .cmp(&a.is_amendment)
            .then_with(|| b.filing_date.cmp(&a.filing_date))
            .then_with(|| b.is_corporate_insider.cmp(&a.is_corporate_insider))
            .then_with(|| b.accession_no.cmp(&a.accession_no))
            .then_with(|| a.line_idx.cmp(&b.line_idx))
    });

    // Count non-amendment lines per (accession, owner, trade_date, tx_code, ownership) so a 4/A
    // changing both shares and price only supersedes unambiguous single-line originals.
    let mut orig_line_counts: HashMap<(String, String, String, String, String), usize> =
        HashMap::new();
    for tx in &txs {
        if !tx.is_amendment {
            let owner_key = tx
                .rpt_owner_cik
                .clone()
                .unwrap_or_else(|| tx.insider_name.trim().to_uppercase());
            *orig_line_counts
                .entry((
                    tx.accession_no.clone(),
                    owner_key,
                    tx.trade_date.clone(),
                    tx.tx_code.clone(),
                    tx.ownership_type.clone(),
                ))
                .or_insert(0) += 1;
        }
    }

    // Drop originals and older 4/A amendments superseded by a newer 4/A matching same
    // shares+ownership, same price+ownership (share-count correction), or unambiguous
    // single-line original filed on/before the 4/A.
    let mut amended_shares: HashMap<(String, String, String, i64, String), String> = HashMap::new();
    let mut amended_price: HashMap<(String, String, String, i64, String), String> = HashMap::new();
    let mut amended_latest_filing: HashMap<(String, String, String, String), String> =
        HashMap::new();
    let mut after_amend = Vec::with_capacity(txs.len());
    for tx in txs {
        let owner_key = tx
            .rpt_owner_cik
            .clone()
            .unwrap_or_else(|| tx.insider_name.trim().to_uppercase());
        let shares_key = (
            owner_key.clone(),
            tx.trade_date.clone(),
            tx.tx_code.clone(),
            rounded_key_i64(tx.shares),
            tx.ownership_type.clone(),
        );
        let price_key = (tx.price.is_finite() && tx.price > 0.0).then(|| {
            (
                owner_key.clone(),
                tx.trade_date.clone(),
                tx.tx_code.clone(),
                rounded_key_i64(tx.price * 10_000.0),
                tx.ownership_type.clone(),
            )
        });
        let base_key = (
            owner_key.clone(),
            tx.trade_date.clone(),
            tx.tx_code.clone(),
            tx.ownership_type.clone(),
        );
        if tx.is_amendment {
            let superseded_by_newer_amendment = amended_shares
                .get(&shares_key)
                .is_some_and(|acc| acc != &tx.accession_no)
                || price_key.as_ref().is_some_and(|pk| {
                    amended_price
                        .get(pk)
                        .is_some_and(|acc| acc != &tx.accession_no)
                });
            if superseded_by_newer_amendment {
                continue;
            }
            amended_shares
                .entry(shares_key)
                .or_insert_with(|| tx.accession_no.clone());
            if let Some(pk) = price_key {
                amended_price
                    .entry(pk)
                    .or_insert_with(|| tx.accession_no.clone());
            }
            amended_latest_filing
                .entry(base_key)
                .and_modify(|d| {
                    if tx.filing_date > *d {
                        *d = tx.filing_date.clone();
                    }
                })
                .or_insert_with(|| tx.filing_date.clone());
            after_amend.push(tx);
        } else {
            let single_orig_superseded = orig_line_counts
                .get(&(
                    tx.accession_no.clone(),
                    owner_key,
                    tx.trade_date.clone(),
                    tx.tx_code.clone(),
                    tx.ownership_type.clone(),
                ))
                .copied()
                .unwrap_or(0)
                == 1
                && amended_latest_filing
                    .get(&base_key)
                    .is_some_and(|amend_dt| amend_dt >= &tx.filing_date);
            if !amended_shares.contains_key(&shares_key)
                && !price_key
                    .as_ref()
                    .is_some_and(|pk| amended_price.contains_key(pk))
                && !single_orig_superseded
            {
                after_amend.push(tx);
            }
        }
    }

    // Pass 2: Deduplicate joint indirect filings across distinct accessions, keeping highest-rank insider
    after_amend.sort_by(|a, b| {
        b.is_corporate_insider
            .cmp(&a.is_corporate_insider)
            .then_with(|| {
                let a_off = !a.insider_title.eq_ignore_ascii_case("Director")
                    && !a.insider_title.contains("10% Owner");
                let b_off = !b.insider_title.eq_ignore_ascii_case("Director")
                    && !b.insider_title.contains("10% Owner");
                b_off.cmp(&a_off)
            })
            .then_with(|| b.filing_date.cmp(&a.filing_date))
            .then_with(|| a.accession_no.cmp(&b.accession_no))
    });

    let mut seen_indirect: HashMap<IndirectDedupKey, String> = HashMap::new();
    let mut out = Vec::with_capacity(after_amend.len());
    for tx in after_amend {
        if tx.ownership_type == "I" {
            let norm_nature = tx
                .nature_of_ownership
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            // Owner identity is part of the key: two different insiders
            // reporting the same-size indirect line must both survive; only
            // the same owner re-reported under another accession collapses.
            let ikey = (
                tx.trade_date.clone(),
                tx.tx_code.clone(),
                rounded_key_i64(tx.shares),
                rounded_key_i64(tx.price * 10_000.0),
                norm_nature,
                tx.rpt_owner_cik.clone(),
            );
            if let Some(prev_acc) = seen_indirect.get(&ikey) {
                if prev_acc != &tx.accession_no {
                    continue; // duplicate joint-filer indirect line from another accession
                }
            } else {
                seen_indirect.insert(ikey, tx.accession_no.clone());
            }
        }
        out.push(tx);
    }
    out
}

fn build_insider_title(
    officer_title: &str,
    is_officer: bool,
    is_director: bool,
    is_ten_pct: bool,
) -> String {
    let mut parts = Vec::new();
    let ot = officer_title.trim();
    if !ot.is_empty() {
        parts.push(ot.to_string());
    } else if is_officer {
        parts.push("Officer".to_string());
    }
    if is_director {
        parts.push("Director".to_string());
    }
    if is_ten_pct {
        parts.push("10% Owner".to_string());
    }
    if parts.is_empty() {
        "Insider".to_string()
    } else {
        parts.join(", ")
    }
}
