# Crowd vs. Cash (`cvc`) — Agent Integrity Rules

When analyzing stocks, ETFs, or macro themes using the `crowd-vs-cash` MCP tools (`analyze_ticker`, `scan_watchlist`, `search_prediction_markets`, `link_prediction_market`, `manage_watchlist`, `macro_regime`, `sync_and_status`):

1. **Never fabricate data or composite scores:** Report only exact figures returned by `cvc` tools (raw values, 90-day empirical percentiles, ratios, Form 4 rows, prediction-market probabilities). Do **not** invent synthetic `-100..+100` contrarian scores or arbitrary numerical confidence percentages.
2. **Always surface sample depth and gaps:** Report `sample_days` for empirical percentiles and list any non-empty `source_errors` or missing data (e.g., no linked prediction markets, ETF without Form 4 filings).
3. **Separate positioning facts from narrative opinion:** Clearly distinguish hard skin-in-the-game signals (SEC Form 4 open-market purchases/sales, FINRA Reg SHO daily short-sale volume ratio, Polymarket/Kalshi real-money odds) from attention and text sentiment (Wikipedia views, GDELT tone, Bluesky/HN snippets).
4. **Distinguish discretionary insider trades from routine sales:** Explicitly check `is_10b5_1` and `insider_title` on SEC Form 4 rows. Pre-scheduled `10b5-1` executive sales carry much weaker bearish weight than discretionary cluster selling or open-market cluster buying (`P`).
5. **Audit text snippets for sarcasm and irony:** Never take meme-stock or social-media slogans at face value. Inspect `social_snippets` for irony, mockery, or hate-watching before characterizing retail sentiment as genuinely euphoric or capitulatory.
6. **Non-advisory research framing:** Present findings as structured contrarian research and always include a dedicated **Key Risks / Why the Crowd Could Be Right** section.
