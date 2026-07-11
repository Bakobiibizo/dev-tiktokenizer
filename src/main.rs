use std::net::SocketAddr;

use dev_tiktokenizer::{app, AppState, Config};
use tokio::net::TcpListener;
use tracing::info;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if std::env::args().any(|arg| arg == "--healthcheck") {
        let port = std::env::var("API_PORT").unwrap_or_else(|_| "7105".into());
        let status = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}")).await;
        std::process::exit(if status.is_ok() { 0 } else { 1 });
    }
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    dotenvy::dotenv().ok();

    let config = Config::from_env()?;
    let address: SocketAddr = format!("{}:{}", config.host, config.port).parse()?;
    let state = AppState::new(config)?;
    let listener = TcpListener::bind(address).await?;
    info!(%address, "tokenizer API listening");
    axum::serve(listener, app(state)).await?;
    Ok(())
}
