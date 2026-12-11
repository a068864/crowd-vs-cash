use std::io::Write as _;
use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches};
use tracing_subscriber::EnvFilter;

use crowd_vs_cash::cli::{Cli, run_cli};
use crowd_vs_cash::cli_banner;
use crowd_vs_cash::cli_style::Theme;
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::error::CvcError;
use crowd_vs_cash::service::CvcService;

const MAIN_STACK_SIZE_BYTES: usize = 8 * 1024 * 1024;

fn write_stderr_line(line: &str) {
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "{line}");
}

fn main() -> ExitCode {
    let builder = std::thread::Builder::new()
        .name("cvc-main".to_string())
        .stack_size(MAIN_STACK_SIZE_BYTES);
    match builder.spawn(run_threaded) {
        Ok(handle) => match handle.join() {
            Ok(code) => code,
            Err(_) => {
                write_stderr_line("fatal: worker thread panicked");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            write_stderr_line(&format!("fatal: failed to spawn main thread: {err}"));
            ExitCode::FAILURE
        }
    }
}

fn run_threaded() -> ExitCode {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(MAIN_STACK_SIZE_BYTES)
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            write_stderr_line(&format!("fatal: failed to initialize async runtime: {err}"));
            return ExitCode::FAILURE;
        }
    };
    rt.block_on(async_main())
}

async fn async_main() -> ExitCode {
    // Always write logs to stderr so stdout remains pure JSON-RPC in `cvc mcp` mode
    let filter = EnvFilter::try_from_env("CVC_LOG").unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    if let Err(error) = Box::pin(run()).await {
        if matches!(error, CvcError::BrokenPipe) {
            tracing::debug!("stdout pipe closed; exiting cleanly");
            return ExitCode::SUCCESS;
        }
        tracing::debug!(?error, "command failed");
        if !matches!(error, CvcError::SyncStorageFailure) {
            write_stderr_line(&crowd_vs_cash::error::render_cli_error(&error));
        }
        return error.exit_code();
    }
    ExitCode::SUCCESS
}

#[expect(
    clippy::expect_used,
    reason = "clap has already validated the argument matches"
)]
async fn run() -> crowd_vs_cash::error::Result<()> {
    // CRT boot plate precedes clap's help on interactive wide terminals.
    let mut cmd = Cli::command().bin_name("cvc");
    if let Some(banner) = cli_banner::render_if_appropriate(&Theme::detect()) {
        cmd = cmd.before_help(banner);
    }
    let cli = Cli::from_arg_matches(&cmd.get_matches()).expect("clap validated arguments");
    cli.validate()?;
    let config = AppConfig::load();
    let service = CvcService::new(config).await?;
    Box::pin(run_cli(cli, service)).await
}
