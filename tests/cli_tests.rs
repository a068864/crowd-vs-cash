#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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
        #[allow(clippy::permissions_set_readonly_false)]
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

#[test]
fn redirected_removal_requires_yes_and_preserves_ticker_history() {
    let dir = TestDir::new("remove");
    init_db(&dir);

    let conn = rusqlite::Connection::open(dir.db_path()).unwrap();
    conn.execute(
        "INSERT INTO tickers (symbol, name, added_at) VALUES ('FOO', 'Foo', 1)",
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
fn root_and_help_output_show_boot_banner() {
    let dir = TestDir::new("banner");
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
            text.contains("CROWD VS. CASH // TERMLINK v0.1.0"),
            "banner missing for args {args:?}:\n{text}"
        );
        assert!(text.contains("RULES  ZERO SCORES · FACTUAL ONLY"));
        // Plate precedes clap's own help text.
        assert!(
            text.find('╔')
                .is_some_and(|banner| text.find("Usage:").is_some_and(|usage| banner < usage))
        );
        // NO_COLOR plus piped streams: the plate must render plain.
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
        .prepare("INSERT INTO tickers (symbol, name, cik, added_at) VALUES (?1, ?2, ?3, 1)")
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
