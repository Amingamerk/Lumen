use std::sync::Arc;

use anyhow::Context;
use lumen_core::secrets::SecretStore;
use lumen_server::app::router;
use lumen_server::auth::SecretStoreAuth;
use lumen_server::config::ServerConfig;

#[cfg(windows)]
fn secret_store() -> anyhow::Result<impl SecretStore> {
    Ok(lumen_core::secrets::WindowsStore::new("Lumen"))
}

#[cfg(unix)]
fn secret_store() -> anyhow::Result<impl SecretStore> {
    use lumen_core::secrets::EncryptedFileStore;
    let data_dir = std::env::var_os("LUMEN_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "/var/lib/lumen".into());
    EncryptedFileStore::from_systemd_credential("Lumen", data_dir.join("secrets.enc"))
        .map_err(|err| anyhow::anyhow!("opening the secret store: {err}"))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "lumen_server=info".into()),
        )
        .init();

    let config = ServerConfig::from_env()?;
    let auth = SecretStoreAuth::new(Arc::new(secret_store()?));
    let app = router(Arc::new(auth));
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .with_context(|| format!("binding {}", config.bind))?;
    tracing::info!(bind = %config.bind, "lumen-server listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
