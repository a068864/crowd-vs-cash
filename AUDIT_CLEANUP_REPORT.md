# Audit Cleanup Report — `refactor/audit-cleanup`

Technical-debt / clean-code refactor of `crowd-vs-cash`, branched off `master@4b78939`.
Nine focused commits, one per numbered step. Every number below comes from command
output recorded in `target/audit/` (logs named per step).

## Commits

| Step | Commit | Change |
|---|---|---|
| 1 (F-3) | `324fd09` | Lint guardrails: `unsafe_code = "forbid"`; `dbg_macro`/`todo`/`unimplemented` = warn |
| 2 (F-2) | `8d396ab` | Shared `tests/common/mod.rs` bootstrap helpers (`db()`, `svc()`, `svc_with_db`, `svc_with_config`); 36 hand-copied setup sites replaced |
| 3 | `8f4833c` | Deletion sweep: test-only `render_macro` moved into `mod tests`; duplicate migration test deleted with its unique assertions migrated |
| 4 (F-1) | `d69f860` | Clippy pedantic autofix, 845 → 480 items; semantic review reverted all `f64::midpoint` swaps (not bit-identical to `(a+b)/2.0` at extremes); zero-fill annotations preserved; protected files untouched |
| 5 (F-2) | `028fdb0` | Split `src/cli_output.rs` (6,195 lines) into 9 files under `src/cli_output/`; render API re-exported unchanged; tests moved per domain |
| 6 (F-4) | `e8231c8` | Stage-extraction in `src/service/sync.rs`: `macro_regime_with_options` fetch/COT/treasury/headlines/diff helpers, `run_watchlist_sync`, wiki slug heal, gnews query, audited pageviews fetch; `sync.rs` cognitive-complexity warnings 3 → 0 |
| 7 (F-5) | `be2a2d8` | Manifest drift guards: identity parity + MCP server config parity tests; `gemini-extension.json` license reconciled to MIT; perturbation-verified (version bump fails exactly the drifted field) |
| 8 (F-6) | `72dbce3` | Subtracted 149 infallible `String`-write `.unwrap()`s (`let _ = writeln!(…)`); narrow `#[expect(reason)]` on provably guarded or frozen sites; `unwrap_used`/`expect_used` ratcheted to **deny** for non-test code |
| 9 (F-7) | `2ce104d` | `UNTRUSTED_TEXT_BOUNDARY` wording pinned and dossier attachment asserted in a test |

## Measured scorecard (before → after)

| Metric | Before (`master`) | After (`HEAD`) | Evidence |
|---|---|---|---|
| Tests | 346 passed, 0 failed | **348 passed, 0 failed** | `baseline-test.log`, `final-test.log` |
| Default clippy warnings | 0 | **0** | `baseline-clippy-default.log`, `final-clippy-default.log` |
| Pedantic + cognitive items | 845 | **476** | `baseline-clippy.log`, `fix2-pedantic.log` |
| `cognitive_complexity` sites | 12 | **9** (`service/sync.rs` 3 → 0) | same logs |
| Non-test `unwrap()` | 174 | **25** | `baseline-unwraps.txt`, `count_panics.py` |
| Non-test `expect()` | 3 | 3 | same |
| `panic!` in non-test src | 0 | 0 | same |
| Largest file | `cli_output.rs` 6,195 lines | `cli_output/dossier.rs` 1,497 lines | `wc -l` |
| src LOC | 39,241 | 39,500 (+259) | line census |
| Golden fixtures | 55 | **55, byte-identical** | `diff -r golden-before-1 golden-final` → exit 0 |

Test count math: 346 − 1 (duplicate migration test deduped) + 2 (manifest drift guards) + 1 (trust-boundary pin) = 348.

Pedantic counts are for the committed tree; intermediate step logs included 5 items
from the temporary golden harness, which was removed at closeout.

LOC growth (+259) is helper signatures, the `CotFetchResults` type alias, `#[expect]`
attributes with reasons, and module headers — no new features.

## Panic-site ratchet (Step 8)

All 28 remaining non-test `unwrap`/`expect` sites carry a narrow
`#[expect(clippy::unwrap_used/expect_used, reason = …)]`:

- `src/stats/forensics.rs` — 19 unwraps, frozen module (T-2), exempted at `mod forensics;`
- `src/stats/macro_metrics.rs` — 4 calendar `NaiveDate::from_ymd_opt` unwraps (fixed valid dates)
- `src/stats/issuers.rs` — 1 unwrap guarded by an immediately preceding non-empty check
- `src/stats/markets.rs` — 1 unwrap guarded by the candidate filter (`yes_prob` is `Some` and finite)
- `src/service/models.rs` — 2 expects in `canonical_parts` (invariant documented)
- `src/main.rs` — 1 expect in `run()` (clap has already validated the argument matches)

`Cargo.toml` sets `unwrap_used = "deny"` and `expect_used = "deny"`. Test code is
exempt via `#![cfg_attr(test, allow(…))]` in `src/lib.rs` and crate-level allows in
`tests/*.rs`. Any new unjustified panic site in production code now fails the build.

## Invariants honored

- Zero semantic drift in `src/stats/` and `src/sources/edgar/` (goldens + full suite after every commit).
- `stats/valuation.rs` and `stats/forensics.rs` byte-unchanged (T-2).
- `cli.rs`/`mcp.rs` dispatch not split (T-1); pub API surface unchanged (T-3).
- Migrations 0001–0010 SQL untouched; `tests/stats_tests.rs` not split; `openwiki/` not hand-edited.
- Per-file CRLF/LF endings preserved byte-exactly across every formatting pass.
- Remaining `cargo fmt --check` diffs are exactly the pre-existing `master` set in
  protected files (`attention.rs:342`, `forensics.rs:893/1612/1625/1709`, `valuation.rs:376`).

## Remaining cognitive-complexity sites (9, out of scope)

`cli.rs:422`, `cli_output/dossier.rs:579`, `cli_output/macro_regime.rs:3`,
`service/dossier.rs:341`, `sources/edgar/form4.rs:61`, `sources/edgar/xbrl.rs:303`,
`stats/flags.rs:33` and `:384`, `stats/valuation.rs:139` — all T-1/T-2-protected or
explicitly out of scope for this refactor.

## Closeout

- Temporary golden harness removed (`src/golden_harness.rs` deleted; `src/lib.rs`
  restored byte-equal to its committed blob). The committed tree is self-contained:
  348 tests pass, default clippy clean, without the harness.
- `git diff HEAD` is empty. Residual: `git status` shows a phantom `M src/stats/forensics.rs`
  (content diff 0 lines; `core.autocrlf=true` EOL expectation only — the repo has no
  `.gitattributes`).
- Branch not pushed.