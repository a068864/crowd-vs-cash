use std::fs;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("cvc-cli-{name}-{}-{unique}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn db_path(&self) -> PathBuf {
        self.0.join("data.db")
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        make_writable(&self.db_path());
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cvc(dir: &TestDir) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cvc"));
    command
        .current_dir(&dir.0)
        .env("CVC_DB_PATH", dir.db_path())
        .env("CVC_DATA_DIR", dir.0.join("config"))
        .env("NO_COLOR", "1")
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("ALL_PROXY", "http://127.0.0.1:9")
        .env("NO_PROXY", "")
        .env_remove("FINNHUB_API_KEY")
        .env_remove("FRED_API_KEY");
    command
}

fn make_readonly(path: &Path) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions).unwrap();
}

#[cfg(unix)]
fn make_writable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(metadata) = fs::metadata(path) {
        let mut permissions = metadata.permissions();
        permissions.set_mode(0o600);
        let _ = fs::set_permissions(path, permissions);
    }
}

#[cfg(not(unix))]
fn make_writable(path: &Path) {
    if let Ok(metadata) = fs::metadata(path) {
        let mut permissions = metadata.permissions();
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "test cleanup restores write permission on Windows"
        )]
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
}

fn init_db(dir: &TestDir) {
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(crowd_vs_cash::db::Db::open(&dir.db_path()))
        .unwrap();
}

struct RejectProxy {
    addr: String,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl RejectProxy {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut buf = [0u8; 512];
                        let _ = stream.read(&mut buf);
                        let _ = stream.write_all(
                            b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }

    fn apply(&self, cmd: &mut Command) {
        cmd.env("HTTP_PROXY", &self.addr)
            .env("HTTPS_PROXY", &self.addr)
            .env("ALL_PROXY", &self.addr)
            .env("NO_PROXY", "");
    }
}

impl Drop for RejectProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn redirected_removal_requires_yes_and_preserves_ticker_history() {
    let dir = TestDir::new("remove");
    init_db(&dir);

    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    conn.execute(
        "INSERT INTO tickers (symbol, name, added_at, watched_at) VALUES ('FOO', 'Foo', 1, '2026-12-01T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO ticker_snapshots (symbol, snapshot_date, captured_at, schema_version, active_flags_json, metrics_json, fingerprint)
         VALUES ('FOO', '2026-01-01', '2026-01-01T00:00:00Z', 1, '[]', '{}', 'fp')",
        [],
    )
    .unwrap();
    drop(conn);

    let output = cvc(&dir).args(["watch", "remove", "FOO"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--yes"));

    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    let tickers: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tickers WHERE symbol = 'FOO'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let history: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM ticker_snapshots WHERE symbol = 'FOO'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!((tickers, history), (1, 1));

    // Explicit --json skips interactive confirmation as documented in --help and README.
    let json_output = cvc(&dir)
        .args(["watch", "remove", "FOO", "--json"])
        .output()
        .unwrap();
    assert_eq!(json_output.status.code(), Some(0));
    let removed: serde_json::Value = serde_json::from_slice(&json_output.stdout).unwrap();
    assert_eq!(removed["symbol"], "FOO");
    assert_eq!(removed["removed"], true);
}

#[test]
fn sync_storage_failure_prints_json_and_exits_two() {
    let dir = TestDir::new("storage");
    init_db(&dir);

    let now = chrono::Utc::now();
    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    for page in 1..=2 {
        let body = if page == 1 {
            "{\"results\":[{\"rank\":1,\"ticker\":\"FOO\",\"mentions\":10}]}"
        } else {
            "{\"results\":[]}"
        };
        conn.execute(
            "INSERT INTO raw_http_cache (cache_key, body_text, fetched_at, expires_at)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                format!("apewisdom:all-stocks:{}:p{page}", now.format("%Y-%m-%d")),
                body,
                now.timestamp(),
                now.timestamp() + 3_600,
            ],
        )
        .unwrap();
    }
    drop(conn);

    make_readonly(&dir.db_path());
    if fs::OpenOptions::new()
        .write(true)
        .open(dir.db_path())
        .is_ok()
    {
        eprintln!("skipping: this user can write to read-only files");
        return;
    }

    let output = cvc(&dir).args(["sync", "--json"]).output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(2),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        report["source_errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| {
                error["message"]
                    .as_str()
                    .is_some_and(|message| message.starts_with("database error:"))
            })
    );
}

#[test]
fn piped_root_and_help_suppress_boot_banner() {
    let dir = TestDir::new("banner-suppressed");
    let arg_sets: [&[&str]; 2] = [&[], &["--help"]];
    for args in arg_sets {
        let output = cvc(&dir).args(args).output().unwrap();
        assert_eq!(
            output.status.code(),
            if args.is_empty() { Some(2) } else { Some(0) },
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        assert!(
            !text.contains("CROWD VS. CASH // TERMLINK"),
            "unexpected banner in piped output for {args:?}:\n{text}"
        );
        assert!(
            !text.contains('╔') && !text.contains("══"),
            "unexpected box-art in piped output for {args:?}:\n{text}"
        );
        assert!(text.contains("Usage:"), "missing Usage: in {text}");
        assert!(!text.contains('\x1b'), "unexpected ANSI in: {text}");
    }
}

#[test]
fn degenerate_ticker_symbols_are_rejected() {
    let dir = TestDir::new("degenerate");
    // "--" and "-." are consumed by clap as flag-like tokens (usage error, exit 2),
    // so they never reach ticker validation.
    for symbol in ["-", ".", "$"] {
        let output = cvc(&dir).args(["analyze", symbol]).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "symbol {symbol:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("invalid ticker symbol"),
            "symbol {symbol:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let output = cvc(&dir).args(["analyze", "--", "-."]).output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "\"-- -.\" reaches validation"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("invalid ticker symbol '-.'"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn empty_search_query_is_rejected() {
    let dir = TestDir::new("empty-query");
    let output = cvc(&dir).args(["search-markets", ""]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Empty search query"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn broken_pipe_immediate_close_exits_zero_without_panic() {
    let dir = TestDir::new("broken-pipe-immediate");
    init_db(&dir);

    let mut child = cvc(&dir)
        .args(["status", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "stderr:\n{stderr}");
    assert!(!stderr.contains("panicked at"), "stderr:\n{stderr}");
    assert!(!stderr.contains("fatal:"), "stderr:\n{stderr}");
}

#[test]
fn broken_pipe_after_10_bytes_on_large_output_exits_zero_without_panic() {
    let dir = TestDir::new("broken-pipe-10b");
    init_db(&dir);

    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    let mut insert = conn
        .prepare("INSERT INTO tickers (symbol, name, cik, added_at, watched_at) VALUES (?1, ?2, ?3, 1, '2026-12-01T00:00:00Z')")
        .unwrap();
    for i in 0..80 {
        let sym = format!("T{i:03}");
        let name = format!("Test Company Number {i:03} Incorporated");
        let cik = format!("{i:010}");
        insert.execute(rusqlite::params![sym, name, cik]).unwrap();
    }
    drop(insert);
    drop(conn);

    let mut child = cvc(&dir)
        .args(["scan", "--limit", "80", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut prefix = [0u8; 10];
    stdout.read_exact(&mut prefix).unwrap();
    drop(stdout);

    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "stderr:\n{stderr}");
    assert!(!stderr.contains("panicked at"), "stderr:\n{stderr}");
    assert!(!stderr.contains("fatal:"), "stderr:\n{stderr}");
}

#[test]
fn invalid_cache_age_env_emits_warning_on_stderr() {
    let dir = TestDir::new("invalid-ttl-env");
    init_db(&dir);

    let output = cvc(&dir)
        .env("CVC_MAX_CACHE_AGE_HOURS", "abc")
        .env("CVC_MAX_SEC_CACHE_AGE_HOURS", "-5")
        .args(["status"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("CVC_MAX_CACHE_AGE_HOURS") && stderr.contains("abc"),
        "missing warning for CVC_MAX_CACHE_AGE_HOURS in stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("CVC_MAX_SEC_CACHE_AGE_HOURS") && stderr.contains("-5"),
        "missing warning for CVC_MAX_SEC_CACHE_AGE_HOURS in stderr:\n{stderr}"
    );
}

#[test]
fn zero_cache_age_ttl_renders_stale_indicators_across_status_scan_and_analyze() {
    let dir = TestDir::new("zero-ttl-stale");
    init_db(&dir);
    let proxy = RejectProxy::start();

    let now_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    conn.execute(
        "INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at, watched_at) VALUES ('AAPL', 'Apple', '0000320193', 'Apple_Inc.', ?1, '2026-12-01T00:00:00Z')",
        [now_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO market_quotes (symbol, source, price, updated_at) VALUES ('AAPL', 'finnhub', 200.0, ?1)",
        [now_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO daily_metrics (symbol, trade_date, wiki_views, finra_short_vol, finra_total_vol, finra_short_ratio, updated_at)
         VALUES ('AAPL', ?1, 10000, 500.0, 1000.0, 0.5, ?2)",
        rusqlite::params![today, now_ts],
    )
    .unwrap();
    drop(conn);

    let status_out = cvc(&dir)
        .env("CVC_MAX_CACHE_AGE_HOURS", "0")
        .args(["status"])
        .output()
        .unwrap();
    assert_eq!(status_out.status.code(), Some(0));
    let status_stdout = String::from_utf8_lossy(&status_out.stdout);
    assert!(
        status_stdout.contains("STALE"),
        "status missing STALE indicator:\n{status_stdout}"
    );

    let scan_out = cvc(&dir)
        .env("CVC_MAX_CACHE_AGE_HOURS", "0")
        .args(["scan"])
        .output()
        .unwrap();
    assert_eq!(scan_out.status.code(), Some(0));
    let scan_stdout = String::from_utf8_lossy(&scan_out.stdout);
    assert!(
        scan_stdout.contains("STALE"),
        "scan missing STALE indicator:\n{scan_stdout}"
    );

    let mut analyze_cmd = cvc(&dir);
    proxy.apply(&mut analyze_cmd);
    let analyze_out = analyze_cmd
        .env("CVC_MAX_CACHE_AGE_HOURS", "0")
        .args(["analyze", "AAPL"])
        .output()
        .unwrap();
    assert_eq!(analyze_out.status.code(), Some(0));
    let analyze_stdout = String::from_utf8_lossy(&analyze_out.stdout);
    assert!(
        analyze_stdout.contains("STALE"),
        "analyze missing STALE indicator:\n{analyze_stdout}"
    );
}

#[test]
fn unresolved_symbol_and_offline_watch_add_fail_without_polluting_watchlist() {
    let dir = TestDir::new("unresolved-hygiene");
    init_db(&dir);
    let proxy = RejectProxy::start();

    let mut add_cmd = cvc(&dir);
    proxy.apply(&mut add_cmd);
    let add_out = add_cmd.args(["watch", "add", "MSFT"]).output().unwrap();
    assert_ne!(
        add_out.status.code(),
        Some(0),
        "offline watch add MSFT should fail; stdout:\n{}",
        String::from_utf8_lossy(&add_out.stdout)
    );

    let mut analyze_cmd = cvc(&dir);
    proxy.apply(&mut analyze_cmd);
    let zzz_out = analyze_cmd.args(["analyze", "ZZZZZZ"]).output().unwrap();
    assert_ne!(
        zzz_out.status.code(),
        Some(0),
        "unresolved analyze ZZZZZZ should fail; stdout:\n{}",
        String::from_utf8_lossy(&zzz_out.stdout)
    );

    let list_out = cvc(&dir)
        .args(["watch", "list", "--json"])
        .output()
        .unwrap();
    assert_eq!(list_out.status.code(), Some(0));
    let list_json: serde_json::Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(
        list_json.as_array().unwrap().len(),
        0,
        "watchlist was polluted: {list_json}"
    );

    let scan_out = cvc(&dir).args(["scan"]).output().unwrap();
    assert_eq!(scan_out.status.code(), Some(0));
    let scan_stdout = String::from_utf8_lossy(&scan_out.stdout);
    assert!(
        scan_stdout.contains("watchlist is empty")
            && !scan_stdout.contains("ZZZZZZ")
            && !scan_stdout.contains("MSFT"),
        "scan was polluted:\n{scan_stdout}"
    );

    // Guardrail: already-known tickers in SQLite still read cached data offline
    let now_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    conn.execute(
        "INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at) VALUES ('KNOWN', 'Known Co', '0000320193', 'Apple_Inc.', ?1)",
        [now_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at) VALUES ('NOWIKI', 'No Wiki Co', '0000320194', NULL, ?1)",
        [now_ts],
    )
    .unwrap();
    for sym in ["KNOWN", "NOWIKI"] {
        conn.execute(
            "INSERT INTO market_quotes (symbol, source, price, updated_at) VALUES (?1, 'finnhub', 120.0, ?2)",
            rusqlite::params![sym, now_ts],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO daily_metrics (symbol, trade_date, finra_short_vol, finra_total_vol, finra_short_ratio, updated_at)
             VALUES (?1, ?2, 400.0, 1000.0, 0.4, ?3)",
            rusqlite::params![sym, today, now_ts],
        )
        .unwrap();
    }
    drop(conn);

    for sym in ["KNOWN", "NOWIKI"] {
        let mut known_cmd = cvc(&dir);
        proxy.apply(&mut known_cmd);
        let known_out = known_cmd.args(["analyze", sym]).output().unwrap();
        assert_eq!(
            known_out.status.code(),
            Some(0),
            "offline analyze of known ticker {sym} failed: {}",
            String::from_utf8_lossy(&known_out.stderr)
        );
        assert!(String::from_utf8_lossy(&known_out.stdout).contains(sym));
    }
}

#[test]
fn macro_total_upstream_failure_exits_three_and_keeps_json_valid() {
    let dir = TestDir::new("macro-total-fail");
    init_db(&dir);
    let proxy = RejectProxy::start();

    let mut human_cmd = cvc(&dir);
    proxy.apply(&mut human_cmd);
    let human_out = human_cmd.args(["macro"]).output().unwrap();
    assert_eq!(
        human_out.status.code(),
        Some(3),
        "stderr:\n{}",
        String::from_utf8_lossy(&human_out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&human_out.stderr).contains("All upstream data sources failed")
    );

    let mut json_cmd = cvc(&dir);
    proxy.apply(&mut json_cmd);
    let json_out = json_cmd.args(["macro", "--json"]).output().unwrap();
    assert_eq!(
        json_out.status.code(),
        Some(3),
        "stderr:\n{}",
        String::from_utf8_lossy(&json_out.stderr)
    );
    let val: serde_json::Value = serde_json::from_slice(&json_out.stdout).unwrap();
    assert_eq!(val["fred_macro"], serde_json::json!([]));
    assert_eq!(val["cftc_macro_cot"], serde_json::json!([]));
    assert_eq!(val["macro_headlines"], serde_json::json!([]));
    assert_eq!(val["data_completeness"]["readiness"], "partial");
}

#[test]
fn analyze_total_upstream_failure_on_known_empty_ticker_exits_three() {
    let dir = TestDir::new("analyze-total-fail");
    init_db(&dir);
    let proxy = RejectProxy::start();

    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    conn.execute(
        "INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at) VALUES ('AAPL', 'Apple', '0000320193', 'Apple_Inc.', 1)",
        [],
    )
    .unwrap();
    drop(conn);

    let mut cmd = cvc(&dir);
    proxy.apply(&mut cmd);
    let out = cmd.args(["analyze", "AAPL", "--json"]).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(3),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        val["data_completeness"]
            .get("ok_dimensions")
            .and_then(|v| v.as_array())
            .is_none_or(Vec::is_empty),
        "unexpected ok_dimensions: {}",
        val["data_completeness"]["ok_dimensions"]
    );
    assert_eq!(
        val["insiders"]["status"], "missing",
        "unsynced CIK must report missing insiders"
    );
    assert_eq!(
        val["insiders"]["reason"], "SEC Form 4 never synced",
        "unsynced CIK must report SEC Form 4 never synced"
    );
    assert!(val["insiders"]["as_of"].is_null());
    assert_eq!(val["market_context"]["quote"]["status"], "missing");
    assert!(String::from_utf8_lossy(&out.stderr).contains("All upstream data sources failed"));
}

#[test]
fn partial_degradation_with_usable_data_still_exits_zero() {
    let dir = TestDir::new("partial-ok");
    init_db(&dir);
    let proxy = RejectProxy::start();

    let now_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    conn.execute(
        "INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at) VALUES ('AAPL', 'Apple', '0000320193', 'Apple_Inc.', ?1)",
        [now_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO market_quotes (symbol, source, price, updated_at) VALUES ('AAPL', 'finnhub', 200.0, ?1)",
        [now_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO macro_series_observations (series_id, observation_date, value, fetched_at)
         VALUES ('TREASURY_DAILY_TGA', ?1, 750000.0, ?2)",
        rusqlite::params![today, now_ts],
    )
    .unwrap();
    drop(conn);

    let mut analyze_cmd = cvc(&dir);
    proxy.apply(&mut analyze_cmd);
    let analyze_out = analyze_cmd.args(["analyze", "AAPL"]).output().unwrap();
    assert_eq!(
        analyze_out.status.code(),
        Some(0),
        "partial analyze should exit 0; stderr:\n{}",
        String::from_utf8_lossy(&analyze_out.stderr)
    );

    let mut macro_cmd = cvc(&dir);
    proxy.apply(&mut macro_cmd);
    let macro_out = macro_cmd.args(["macro"]).output().unwrap();
    assert_eq!(
        macro_out.status.code(),
        Some(0),
        "partial macro should exit 0; stderr:\n{}",
        String::from_utf8_lossy(&macro_out.stderr)
    );
}

#[test]
fn mcp_eof_before_initialize_exits_zero_silently() {
    let dir = TestDir::new("mcp-eof");
    init_db(&dir);

    let child = cvc(&dir)
        .args(["mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.is_empty(),
        "expected empty stdout, got: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        output.stderr.is_empty(),
        "expected empty stderr, got: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn mcp_initialize_and_tools_list_round_trip() {
    let dir = TestDir::new("mcp-roundtrip");
    init_db(&dir);

    let mut child = cvc(&dir)
        .args(["mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        let reqs = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            "not-json-garbage-line\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
            "\n",
        );
        stdin.write_all(reqs.as_bytes()).unwrap();
        stdin.flush().unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let msgs: Vec<serde_json::Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(msgs.len(), 2, "stdout:\n{stdout}");
    assert_eq!(msgs[0]["id"], 1);
    assert_eq!(msgs[1]["id"], 2);
    let tool_names: Vec<&str> = msgs[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for expected in [
        "get_dossier",
        "get_filing_diff",
        "scan_watchlist",
        "get_macro_regime",
        "sync_ticker",
    ] {
        assert!(
            tool_names.contains(&expected),
            "missing {expected} in {tool_names:?}"
        );
    }
}

#[test]
fn mcp_non_initialize_request_before_handshake_exits_nonzero() {
    let dir = TestDir::new("mcp-bad-preinit");
    init_db(&dir);

    let mut child = cvc(&dir)
        .args(["mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(br#"{"jsonrpc":"2.0","id":1,"result":{}}"#)
            .unwrap();
        stdin.write_all(b"\n").unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn narrow_columns_40_and_60_scan_and_analyze_do_not_overflow() {
    let dir = TestDir::new("narrow-cols");
    init_db(&dir);
    let proxy = RejectProxy::start();

    let now_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    conn.execute(
        "INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at, watched_at) VALUES ('AAPL', 'Apple Incorporated Long Name', '0000320193', 'Apple_Inc.', ?1, '2026-12-01T00:00:00Z')",
        [now_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO market_quotes (symbol, source, price, updated_at) VALUES ('AAPL', 'finnhub', 212.34, ?1)",
        [now_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO daily_metrics (symbol, trade_date, wiki_views, finra_short_vol, finra_total_vol, finra_short_ratio, updated_at)
         VALUES ('AAPL', ?1, 12345, 650.0, 1000.0, 0.65, ?2)",
        rusqlite::params![today, now_ts],
    )
    .unwrap();
    drop(conn);

    for cols in [40usize, 60, 116] {
        let scan_out = cvc(&dir)
            .env("COLUMNS", cols.to_string())
            .args(["scan"])
            .output()
            .unwrap();
        assert_eq!(scan_out.status.code(), Some(0));
        let scan_stdout = String::from_utf8_lossy(&scan_out.stdout);
        for line in scan_stdout.lines() {
            assert!(
                crowd_vs_cash::cli_style::visible_width(line) <= cols,
                "scan overflow at COLUMNS={cols} (width={}): {line}",
                crowd_vs_cash::cli_style::visible_width(line)
            );
        }

        let mut analyze_cmd = cvc(&dir);
        proxy.apply(&mut analyze_cmd);
        let analyze_out = analyze_cmd
            .env("COLUMNS", cols.to_string())
            .args(["analyze", "AAPL"])
            .output()
            .unwrap();
        assert_eq!(analyze_out.status.code(), Some(0));
        let analyze_stdout = String::from_utf8_lossy(&analyze_out.stdout);
        for line in analyze_stdout.lines() {
            assert!(
                crowd_vs_cash::cli_style::visible_width(line) <= cols,
                "analyze overflow at COLUMNS={cols} (width={}): {line}",
                crowd_vs_cash::cli_style::visible_width(line)
            );
        }
    }
}

#[test]
fn watch_remove_missing_ticker_reports_not_on_watchlist_without_tty() {
    let dir = TestDir::new("watch_remove_missing");
    let out = cvc(&dir)
        .args(["watch", "remove", "NOSUCH"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "expected exit 1");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("NOSUCH") && stderr.contains("not on your watchlist"),
        "expected missing-ticker error on stderr, got: {stderr:?}"
    );
    assert!(
        !stderr.contains("--yes") && !stderr.contains("interactive terminal"),
        "should not blame --yes or terminal for missing ticker: {stderr:?}"
    );
}

#[test]
fn unlink_nonexistent_contract_exits_nonzero_with_clear_error() {
    let dir = TestDir::new("unlink_missing");
    init_db(&dir);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let db = crowd_vs_cash::db::Db::open(&dir.db_path()).await.unwrap();
        let rec = crowd_vs_cash::db::repo::TickerMetadata {
            symbol: "NVDA".to_string(),
            name: "Nvidia Corp".to_string(),
            cik: Some("0001045810".to_string()),
            wiki_slug: None,
            added_at: 1_700_000_000,
        };
        db.upsert_cached_ticker(&rec).await.unwrap();
        db.upsert_event_link(
            "NVDA",
            "kalshi",
            "KXNVDA",
            "Nvidia milestone",
            "bullish",
            Some("https://kalshi.com/markets/kxnvd"),
        )
        .await
        .unwrap();
    });

    let miss = cvc(&dir)
        .args(["unlink", "NVDA", "nonexistent-contract"])
        .output()
        .unwrap();
    assert_eq!(miss.status.code(), Some(1), "missing unlink should fail");
    let miss_stderr = String::from_utf8_lossy(&miss.stderr);
    assert!(
        miss_stderr.contains("No active link"),
        "expected clear missing-link error on stderr, got: {miss_stderr:?}"
    );

    let hit = cvc(&dir)
        .args(["unlink", "NVDA", "KXNVDA", "--json"])
        .output()
        .unwrap();
    assert_eq!(hit.status.code(), Some(0), "existing unlink should succeed");
    let val: serde_json::Value = serde_json::from_slice(&hit.stdout).unwrap();
    assert_eq!(val["unlinked"]["external_id"], "KXNVDA");
}

#[test]
fn status_normalizes_mixed_path_separators() {
    let dir = TestDir::new("status_paths");
    let forward_dir = dir.0.to_string_lossy().replace('\\', "/");
    let out = Command::new(env!("CARGO_BIN_EXE_cvc"))
        .env("CVC_DATA_DIR", &forward_dir)
        .env_remove("CVC_DB_PATH")
        .env_remove("FINNHUB_API_KEY")
        .env_remove("FRED_API_KEY")
        .env("NO_COLOR", "1")
        .args(["status"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let db_line = stdout
        .lines()
        .find(|line| line.trim_start().starts_with("Database"))
        .expect("missing Database row in status");
    let path_part = db_line
        .trim_start()
        .strip_prefix("Database")
        .unwrap()
        .trim();
    assert!(
        !(path_part.contains('/') && path_part.contains('\\')),
        "Database path mixed separators: {path_part:?}"
    );
}

#[test]
fn cli_cached_only_ticker_excluded_from_watch_list_and_scan_until_watched() {
    let dir = TestDir::new("cached-only-watchlist");
    init_db(&dir);
    let proxy = RejectProxy::start();

    let now_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    conn.execute(
        "INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at, watched_at)
         VALUES ('CACH', 'Cached Corp', '0000320193', 'Apple_Inc.', ?1, NULL)",
        [now_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO market_quotes (symbol, source, price, updated_at) VALUES ('CACH', 'finnhub', 150.0, ?1)",
        [now_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO ticker_snapshots (symbol, snapshot_date, captured_at, schema_version, active_flags_json, metrics_json, fingerprint)
         VALUES ('CACH', '2026-12-01', '2026-12-01T00:00:00Z', 1, '[]', '{}', 'fp')",
        [],
    )
    .unwrap();
    drop(conn);

    // 1. Offline analyze succeeds on cached-only ticker, while watch list and scan stay empty.
    let mut analyze_cmd = cvc(&dir);
    proxy.apply(&mut analyze_cmd);
    let analyze_out = analyze_cmd.args(["analyze", "CACH"]).output().unwrap();
    assert_eq!(analyze_out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&analyze_out.stdout).contains("CACH"));

    let list_empty = cvc(&dir)
        .args(["watch", "list", "--json"])
        .output()
        .unwrap();
    assert_eq!(list_empty.status.code(), Some(0));
    let list_json: serde_json::Value = serde_json::from_slice(&list_empty.stdout).unwrap();
    assert_eq!(list_json, serde_json::json!([]));

    let scan_empty = cvc(&dir).args(["scan"]).output().unwrap();
    assert_eq!(scan_empty.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&scan_empty.stdout).contains("watchlist is empty"));

    let rm_unwatched = cvc(&dir)
        .args(["watch", "remove", "CACH", "--yes"])
        .output()
        .unwrap();
    assert_eq!(rm_unwatched.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rm_unwatched.stderr).contains("not on your watchlist"));

    // 2. Promoting to watched makes it visible to watch list and scan.
    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    conn.execute(
        "UPDATE tickers SET watched_at = '2026-12-01T12:00:00Z' WHERE symbol = 'CACH'",
        [],
    )
    .unwrap();
    drop(conn);

    let list_one = cvc(&dir)
        .args(["watch", "list", "--json"])
        .output()
        .unwrap();
    assert_eq!(list_one.status.code(), Some(0));
    let list_one_json: serde_json::Value = serde_json::from_slice(&list_one.stdout).unwrap();
    assert_eq!(list_one_json.as_array().unwrap().len(), 1);
    assert_eq!(list_one_json[0]["symbol"], "CACH");
    assert_eq!(list_one_json[0]["watched_at"], "2026-12-01T12:00:00Z");

    let scan_one = cvc(&dir).args(["scan", "--json"]).output().unwrap();
    assert_eq!(scan_one.status.code(), Some(0));
    let scan_one_json: serde_json::Value = serde_json::from_slice(&scan_one.stdout).unwrap();
    assert_eq!(scan_one_json.as_array().unwrap().len(), 1);
    assert_eq!(scan_one_json[0]["symbol"], "CACH");

    // 3. Removing unwatches cleanly while preserving cached snapshot history.
    let rm_ok = cvc(&dir)
        .args(["watch", "remove", "CACH", "--yes"])
        .output()
        .unwrap();
    assert_eq!(rm_ok.status.code(), Some(0));

    let list_after = cvc(&dir)
        .args(["watch", "list", "--json"])
        .output()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&list_after.stdout).unwrap(),
        serde_json::json!([])
    );

    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    let snaps: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM ticker_snapshots WHERE symbol = 'CACH' AND snapshot_date = '2026-12-01'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let watched_at: Option<String> = conn
        .query_row(
            "SELECT watched_at FROM tickers WHERE symbol = 'CACH'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(snaps, 1);
    assert_eq!(watched_at, None);
}
