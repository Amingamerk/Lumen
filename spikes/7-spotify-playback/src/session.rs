//! The playback account's `sp_dc`, in its own Credential Manager entry. The
//! import session is a different entry and is never read here.

use std::collections::HashMap;

use keyring_core::{Entry, Error, api::CredentialStoreApi};
use windows_native_keyring_store::Store;

pub const SERVICE: &str = "lumen-spotify-playback";
const KEY: &str = "sp_dc";

/// Keyring errors are replaced by fixed text: some of them carry the secret.
fn entry(service: &str) -> anyhow::Result<Entry> {
    let local = HashMap::from([("persistence", "Local")]);
    Store::new()
        .and_then(|store| store.build(service, KEY, Some(&local)))
        .map_err(|_| anyhow::anyhow!("Credential Manager is not available"))
}

pub fn save(service: &str, sp_dc: &str) -> anyhow::Result<()> {
    entry(service)?
        .set_secret(sp_dc.as_bytes())
        .map_err(|_| anyhow::anyhow!("could not save to Credential Manager"))
}

pub fn exists(service: &str) -> anyhow::Result<bool> {
    match entry(service)?.get_secret() {
        Ok(_) => Ok(true),
        Err(Error::NoEntry) => Ok(false),
        Err(_) => anyhow::bail!("could not read Credential Manager"),
    }
}

/// Succeeds when there was nothing to delete.
pub fn forget(service: &str) -> anyhow::Result<()> {
    match entry(service)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(_) => anyhow::bail!("could not delete from Credential Manager"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "writes and deletes a test entry in Credential Manager"]
    fn round_trip() {
        let service = "lumen-spotify-playback-test";
        forget(service).unwrap();
        assert!(!exists(service).unwrap());
        save(service, "FAKE-VALUE").unwrap();
        assert!(exists(service).unwrap());
        forget(service).unwrap();
        assert!(!exists(service).unwrap());
    }
}
