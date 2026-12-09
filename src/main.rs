use clap::{CommandFactory, FromArgMatches};
use tracing_subscriber::EnvFilter;

use crowd_vs_cash::cli::{Cli, run_cli};
use crowd_vs_cash::cli_banner;
use crowd_vs_cash::cli_style::Theme;
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::service::CvcService;

#[tokio::main]
async fn main() {
    // Always write logs to stderr so stdout remains pure JSON-RPC in `cvc mcp` mode
    let filter = EnvFilter::try_from_env("CVC_LOG").unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    if let Err(error) = run().await {
        tracing::debug!(?error, "command failed");
        eprintln!("{}", crowd_vs_cash::error::render_cli_error(&error));
        std::process::exit(1);
    }
}

#[expect(
    clippy::expect_used,
    reason = "clap has already validated the argument matches"
)]
async fn run() -> crowd_vs_cash::error::Result<()> {
    // CRT boot plate precedes clap's help on root `cvc` and `cvc --help`.
    let cmd = Cli::command()
        .bin_name("cvc")
        .before_help(cli_banner::render(&Theme::detect()));
    let cli = Cli::from_arg_matches(&cmd.get_matches()).expect("clap validated arguments");
    cli.validate()?;
    let config = AppConfig::load();
    let service = CvcService::new(config).await?;
    run_cli(cli, service).await
}
