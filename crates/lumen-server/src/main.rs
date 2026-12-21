use std::sync::Arc;

use anyhow::Context;
use lumen_core::library::Library;
use lumen_core::paths::AppPaths;
use lumen_core::secrets::SecretStore;
use lumen_core::sources::youtube::SystemClock;
use lumen_server::app::router_with;
use lumen_server::auth::SecretStoreAuth;
use lumen_server::config::ServerConfig;
use lumen_server::cover::CoverArtSource;
use lumen_server::data::LibraryData;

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

#[cfg(unix)]
fn data_dir() -> std::path::PathBuf {
    app_paths().data_dir
}

/// Folders from `LUMEN_DATA_DIR` and, for the caches, `LUMEN_CACHE_DIR`.
fn app_paths() -> AppPaths {
    let mut paths = AppPaths::from_data_dir(
        std::env::var_os("LUMEN_DATA_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "/var/lib/lumen".into()),
    );
    if let Some(cache) = std::env::var_os("LUMEN_CACHE_DIR") {
        paths.cache_dir = cache.into();
    }
    paths
}

fn open_library(paths: &AppPaths) -> anyhow::Result<Arc<LibraryData>> {
    let library = Library::open(&paths.data_dir.join("lumen.db"), SystemClock::default())
        .map_err(|err| anyhow::anyhow!("opening the library: {err}"))?;
    Ok(Arc::new(LibraryData::new(Arc::new(library))))
}

fn open_art(paths: &AppPaths) -> anyhow::Result<Arc<dyn CoverArtSource>> {
    use lumen_core::art::{ArtCache, CACHE_CAP_BYTES, HttpFetch, SystemClock};
    let cache = ArtCache::open(
        HttpFetch::default(),
        SystemClock::default(),
        // The art folder follows the cache folder once one is set.
        if std::env::var_os("LUMEN_CACHE_DIR").is_some() {
            paths.cache_dir.join("art")
        } else {
            paths.data_dir.join("art")
        },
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
            Err(err) => {
                tracing::warn!(%err, "could not listen for SIGTERM; only ctrl-c stops the server");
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

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("init-auth") {
        if args.len() > 1 {
            anyhow::bail!(
                "init-auth takes no arguments; give LUMEN_USERNAME and LUMEN_PASSWORD or two lines on stdin"
            );
        }
        return init_auth();
    }

    let config = ServerConfig::from_env()?;
    let auth = SecretStoreAuth::new(Arc::new(secret_store()?));
    let paths = app_paths();
    let art = open_art(&paths)?;
    let library = open_library(&paths)?;
    let app = router_with(Arc::new(auth), Some(art), Some(library));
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
