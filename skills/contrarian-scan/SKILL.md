---
name: contrarian-scan
description: >-
  Run a rigorous, fact-grounded second-level contrarian investing audit on a
  stock ticker, macro ETF, watchlist, or US macro theme using the crowd-vs-cash
  (cvc) MCP server. Grounded in Howard Marks's "I Beg to Differ" framework:
  separate consensus comfort from true extremes, test what is already priced in,
  avoid knee-jerk contrarianism, and audit retail/insider/prediction-market
  positioning without synthetic scores.
---

# Contrarian Scan (`crowd-vs-cash`)

Follow this procedure whenever the user requests a contrarian analysis, hype-vs-reality check, watchlist scan, or macro crowd-consensus audit.

## Core Analytical Philosophy (*I Beg to Differ*)

* **Second-level thinking, not mechanical screens:** Readily available quantitative data (including `cvc`'s own 90-day percentiles and `empirical_flags`) is a starting point, never a formula for easy answers. Edge comes from interpreting *what the numbers signify*, assessing *qualitative/psychological extremes*, and judging *how current prices and odds compare to the range of plausible future outcomes*.
* **No knee-jerk contrarianism:** The herd is not always wrong, and contrarianism is *not* blindly fading every rally or buying every dip ("just because no one else will jump in front of a Mack truck doesn't mean you should"). Contrarian divergence pays primarily at **overdone extremes**—when an asset sits on a *"pedestal of popularity"* (uniform admiration, safety-in-numbers buying) or in *"uninvestable" discomfort* (neglect, stigma, or capitulation).
* **Dare to be wrong (and early):** Conventional positioning yields average results; unconventional positioning is necessary to outperform but necessarily carries the risk of underperforming—and of looking wrong for an extended stretch before being vindicated. Never present a contrarian read as a riskless trade or short-term timing trigger.
* **Current conditions over short-term macro timing:** Short-term macro variables (next-quarter inflation, Fed path, recession timing) are largely unknowable beyond consensus, and even a known negative event is only bearish if it is *not* already priced in. Calibrate aggressiveness vs. defensiveness to **current sentiment/positioning extremes**, and separate short-term quarterly noise from multi-year fundamentals.

## Step 1: Gather Raw Empirical Evidence

1. **Single ticker or macro ETF:**
   * Call `analyze_ticker(symbol, refresh=false)` (set `refresh=true` only if the user explicitly asks for a live refresh).
   * If `linked_markets` is empty and the ticker is a widely followed stock or macro ETF (`SPY`, `QQQ`, `TLT`, `NVDA`, `TSLA`, etc.), call `search_prediction_markets(query)` for the company name or primary macro catalyst (e.g., `"Fed"`, `"recession"`, company name) and mention any live relevant contracts so the user can choose to link them with `link_prediction_market`.
   * Inspect data hygiene before interpreting percentiles: check `sample_days` (e.g., thin post-IPO history) and verify that `wikipedia.slug` matches the actual public article rather than an obscure legal-entity redirect (if mismatched, note it and suggest `manage_watchlist` / `cvc watch add --wiki-slug`).
2. **Watchlist triage:**
   * Call `scan_watchlist(sort_by="flag_count")` (or the user's chosen objective sort field: `wiki_pct_desc`, `short_pct_desc`, `insider_buys_desc`, `odds_move_desc`, `gdelt_vol_desc`).
   * Follow up with `analyze_ticker` on the top 1–3 flagged names if the user wants a deep dive.
3. **Macro blindspot check:**
   * Call `macro_regime(refresh=false)` to retrieve Polymarket + Kalshi Fed/recession/inflation probabilities alongside 90-day GDELT macro coverage and tone percentiles.
   * Treat macro outputs strictly as a gauge of **what consensus is currently pricing in and obsessing over**, not as a short-term macro forecasting or market-timing signal.

## Step 2: Cross-Examine Facts (Second-Level Audit, No Synthetic Scoring)

Evaluate the returned JSON along five independent dimensions without collapsing them into a fake composite score or fabricated confidence percentage:

1. **Attention, Media Velocity & Popularity Regime:**
   * Compare Wikipedia `ratio_7d_to_90d_median` + `percentile_90d` (`sample_days >= 30`, confirming valid `slug`) and GDELT `vol_percentile_90d` + `tone_percentile_90d` (`sample_days >= 20`).
   * Classify the attention regime qualitatively: **pedestal of popularity** (crowded consensus comfort / "safety in numbers"), **"uninvestable" neglect or revulsion** (idiosyncratic discomfort where conventional institutions avoid errors of commission), or **unremarkable mid-range consensus** (no extreme to fade).
2. **Sarcasm, Narrative & Time-Horizon Audit:**
   * Read every item in `headlines` and `social_snippets`. Explicitly identify whether bullish or bearish phrasing is **ironic, sarcastic, or hate-watching** (e.g., sarcastic "literally cannot go tits up" comments during a rally or mocking moat narratives). Do not treat ironic posts as sincere euphoria.
   * Distinguish **short-term noise** (next-quarter prints, index-flow chatter, short-horizon macro panic) from **structural multi-year considerations**, noting whether the crowd appears fixated on short-term preoccupations.
3. **Hard Skin-in-the-Game Positioning & "What's Priced In?":**
   * **SEC Form 4 (`insiders_90d`):** Check `distinct_buyers`, `buys_usd`, `sells_usd`, and inspect `notable_transactions`. Explicitly separate discretionary open-market buys (`P`) and cluster sales from routine `is_10b5_1: true` executive sales (`S`) or IPO/offering-day liquidity artifacts.
   * **FINRA Short Volume (`finra_short`):** Note `avg_10d_short_ratio` vs. `median_90d_short_ratio` and `percentile_90d` (plus latest single-day ratio when `latest_short_vol` / `latest_total_vol` diverges sharply from the 10-day average). Remember that FINRA daily short volume reflects off-exchange market-maker/short flow rather than net short interest, so treat top/bottom deciles as *relative* positioning context rather than standalone proof of a squeeze.
   * **Prediction Markets (`linked_markets` or live search results):** Note current `yes_prob`, `delta_7d`, `delta_14d`, and `volume_usd` (discount thin/illiquid contracts). Apply the **"priced-in" test**: a widely cited risk is only bearish if it is *not* already embedded in real-money odds and sentiment, and lofty priced-in probabilities raise the hurdle for positive surprise.
4. **Marks's Four-Question Second-Level Contrarian Test:**
   Explicitly answer all four questions before claiming any contrarian edge:
   1. **What is the herd doing?** (Consensus narrative, attention velocity, and positioning direction.)
   2. **Why is it doing it?** (Steelman the fundamental, catalyst, or institutional rationale driving the crowd.)
   3. **What—if anything—is wrong with what it's doing?** (Concrete narrative-vs.-positioning dislocation, exhausted extreme, or mispriced consensus psychology—or state plainly that **consensus appears aligned with no clear contrarian edge**.)
   4. **What is the asymmetric payoff and risk of being wrong?** (Compare what happens if consensus turns out right vs. if a contrarian view turns out right, and note the **early-wrongness / holding-pain risk** of acting ahead of a turn.)
5. **Dislocation Verdict:**
   * State clearly whether attention/narrative and hard positioning **agree** (consensus trend; fading it would be knee-jerk contrarianism) or **diverge at an extreme** (potential crowded top / pedestal of popularity, or hated/neglected inflection).

## Step 3: Output Format (Contrarian Dossier)

Present your findings concisely using this structure:

1. **Empirical Flags & Snapshot Table:** List exact `empirical_flags` and a compact Markdown table of the raw metrics returned (with `sample_days` and any slug or history caveats).
2. **Crowd Narrative, Sarcasm & Popularity Regime:** 2–4 sentences summarizing what headlines and social snippets actually say (explicitly flagging any detected irony/sarcasm), whether the asset sits on a *pedestal of popularity*, in *"uninvestable" discomfort*, or in mid-range consensus, and whether crowd attention is dominated by short-term noise.
3. **Positioning & Real-Money Reality ("What's Priced In?"):** Bullet summary of SEC Form 4 open-market trades (citing names/titles/`is_10b5_1` and liquidity context), FINRA short-volume percentile, and linked/live Polymarket & Kalshi odds shifts—highlighting what expectations appear already priced in versus overlooked.
4. **Second-Level Contrarian Read (Dislocation vs. Consensus):** Concise synthesis walking through *what the herd is doing → why → what's wrong, if anything → asymmetric payoff & holding-horizon implications*. State clearly whether a genuine dislocation exists or whether fading the crowd would be knee-jerk—no fabricated numeric scores or confidence percentages.
5. **Key Risks / Why the Crowd Could Be Right ("Mack Truck" & Dare-to-Be-Wrong Check):** 2–3 concrete invalidation triggers or fundamental reasons the consensus view could persist, plus the risk of **being early / looking wrong** even if the long-term thesis proves right.
6. **Data Freshness & Caveats:** Note any `source_errors`, short `sample_days`, Wikipedia slug mismatches, or missing linked markets; for macro scans, reiterate humility on short-term macro timing (*current conditions over forecasts*); close with a brief non-advisory research disclaimer.
