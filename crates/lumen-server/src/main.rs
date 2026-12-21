use std::sync::Arc;

use anyhow::Context;
use lumen_core::secrets::SecretStore;
use lumen_server::app::router_with_art;
use lumen_server::auth::SecretStoreAuth;
use lumen_server::config::ServerConfig;
use lumen_server::cover::CoverArtSource;

#[cfg(windows)]
fn secret_store() -> anyhow::Result<impl SecretStore> {
    Ok(lumen_core::secrets::WindowsStore::new("Lumen"))
}

#[cfg(unix)]
fn secret_store() -> anyhow::Result<impl SecretStore> {
    use lumen_core::secrets::EncryptedFileStore;
    EncryptedFileStore::from_systemd_credential("Lumen", data_dir().join("secrets.enc"))
        .map_err(|err| anyhow::anyhow!("opening the secret store: {err}"))
}

fn data_dir() -> std::path::PathBuf {
    std::env::var_os("LUMEN_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "/var/lib/lumen".into())
}

fn open_art() -> anyhow::Result<Arc<dyn CoverArtSource>> {
    use lumen_core::art::{ArtCache, CACHE_CAP_BYTES, HttpFetch, SystemClock};
    let cache = ArtCache::open(
        HttpFetch::default(),
        SystemClock::default(),
        data_dir().join("art"),
        CACHE_CAP_BYTES,
    )
    .map_err(|err| anyhow::anyhow!("opening the art cache: {err}"))?;
    Ok(Arc::new(cache))
}

/// Reads the credential from the environment or stdin and stores it.
fn init_auth() -> anyhow::Result<()> {
    let credential = lumen_server::init_auth::read_credential(
        |key| std::env::var(key).ok(),
        &mut std::io::stdin().lock(),
    )?;
    lumen_server::init_auth::store_credential(Arc::new(secret_store()?), &credential)?;
    println!(
        "stored the OpenSubsonic credential for {}",
        credential.username
    );
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "lumen_server=info".into()),
        )
        .init();

    if std::env::args().nth(1).as_deref() == Some("init-auth") {
        return init_auth();
    }

    let config = ServerConfig::from_env()?;
    let auth = SecretStoreAuth::new(Arc::new(secret_store()?));
    let art = open_art()?;
    let app = router_with_art(Arc::new(auth), Some(art));
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .with_context(|| format!("binding {}", config.bind))?;
    tracing::info!(bind = %config.bind, "lumen-server listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            shutdown_signal().await;
        })
        .await?;
    Ok(())
}
