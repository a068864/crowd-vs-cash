use clap::Parser;
use tracing_subscriber::EnvFilter;

use crowd_vs_cash::cli::{run_cli, Cli};
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::service::CvcService;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Always write logs to stderr so stdout remains pure JSON-RPC in `cvc mcp` mode
    let filter = EnvFilter::try_from_env("CVC_LOG").unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    let cli = Cli::parse();
    let config = AppConfig::load();
    let service = CvcService::new(config).await?;
    run_cli(cli, service).await
}
