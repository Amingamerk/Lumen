//! Secrets in Windows Credential Manager. A secret larger than one credential
//! is split into numbered chunks plus a manifest.

use std::sync::{Mutex, PoisonError};

#[cfg(windows)]
use keyring_core::api::CredentialStoreApi;
#[cfg(windows)]
use keyring_core::{Entry, Error};
#[cfg(windows)]
use std::collections::HashMap;
#[cfg(windows)]
use windows_native_keyring_store::Store;

#[cfg(unix)]
#[path = "secrets_unix.rs"]
mod unix;
#[cfg(unix)]
pub use unix::EncryptedFileStore;

/// Windows rejects a generic credential blob above this size
/// (`CRED_MAX_CREDENTIAL_BLOB_SIZE`).
const MAX_ENTRY_BYTES: usize = 2560;
/// Upper bound on the chunks one secret may use: 40 KiB.
const MAX_CHUNKS: usize = 16;
const MANIFEST_KEY: &str = "manifest";

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum SecretError {
    #[error("Windows Credential Manager failed")]
    Store,
    #[error("the secret is too large to store")]
    TooLarge,
}

/// A secret key/value store: Credential Manager in the app, memory in tests.
pub trait SecretStore: Send + Sync + 'static {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError>;
    fn set(&self, key: &str, value: &[u8]) -> Result<(), SecretError>;
    /// Deleting a missing key succeeds.
    fn delete(&self, key: &str) -> Result<(), SecretError>;
}

/// Windows Credential Manager, through the `keyring` project's Windows store.
#[cfg(windows)]
pub struct WindowsStore {
    service: &'static str,
}

#[cfg(windows)]
impl WindowsStore {
    pub fn new(service: &'static str) -> Self {
        Self { service }
    }

    /// Entries persist on this machine only. The default, `Enterprise`, can
    /// roam with a domain profile.
    fn entry(&self, key: &str) -> Result<Entry, SecretError> {
        let local = HashMap::from([("persistence", "Local")]);
        Store::new()
            .and_then(|store| store.build(self.service, key, Some(&local)))
            .map_err(|_| SecretError::Store)
    }
}

/// The store's own errors can carry stored bytes, so they are dropped.
#[cfg(windows)]
impl SecretStore for WindowsStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
        match self.entry(key)?.get_secret() {
            Ok(secret) => Ok(Some(secret)),
            Err(Error::NoEntry) => Ok(None),
            Err(_) => Err(SecretError::Store),
        }
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), SecretError> {
        self.entry(key)?
            .set_secret(value)
            .map_err(|_| SecretError::Store)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(_) => Err(SecretError::Store),
        }
    }
}

/// One secret of any reasonable size in a [`SecretStore`].
///
/// The chunks live in one of two slots and the manifest, `{slot}:{count}`, names
/// the one that counts. A save fills the other slot and then writes the
/// manifest, which is the only commit: until then the old secret is whole.
pub struct ChunkedSecret<S> {
    store: S,
    /// Held for each call, so a load never reads a slot a save is writing.
    turn: Mutex<()>,
}

/// Where the chunks of one secret are.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    /// Written before there were slots: the manifest is a bare count.
    Legacy,
    A,
    B,
}

impl Slot {
    const ALL: [Self; 3] = [Self::Legacy, Self::A, Self::B];

    fn chunk_key(self, index: usize) -> String {
        match self {
            Self::Legacy => format!("chunk-{index}"),
            Self::A => format!("chunk-0-{index}"),
            Self::B => format!("chunk-1-{index}"),
        }
    }

    /// The slot and chunk count a manifest names.
    fn read(manifest: &[u8]) -> Option<(Self, usize)> {
        let text = std::str::from_utf8(manifest).ok()?;
        let (slot, count) = match text.split_once(':') {
            None => (Self::Legacy, text),
            Some(("0", count)) => (Self::A, count),
            Some(("1", count)) => (Self::B, count),
            Some(_) => return None,
        };
        let count = count.parse::<usize>().ok()?;
        (count <= MAX_CHUNKS).then_some((slot, count))
    }

    fn manifest(self, count: usize) -> String {
        match self {
            Self::Legacy => count.to_string(),
            Self::A => format!("0:{count}"),
            Self::B => format!("1:{count}"),
        }
    }
}

impl<S: SecretStore> ChunkedSecret<S> {
    pub fn new(store: S) -> Self {
        Self {
            store,
            turn: Mutex::new(()),
        }
    }

    /// Replaces the secret. After an error, or a kill at any point, the stored
    /// secret is exactly the old one or exactly the new one.
    pub fn save(&self, secret: &[u8]) -> Result<(), SecretError> {
        let chunks = secret.chunks(MAX_ENTRY_BYTES);
        let count = chunks.len();
        if count > MAX_CHUNKS {
            return Err(SecretError::TooLarge);
        }
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let old = self.store.get(MANIFEST_KEY)?;
        let old = old.as_deref().and_then(Slot::read).map(|(slot, _)| slot);
        let slot = if old == Some(Slot::A) {
            Slot::B
        } else {
            Slot::A
        };
        let written = chunks
            .enumerate()
            .try_for_each(|(index, chunk)| self.store.set(&slot.chunk_key(index), chunk))
            .and_then(|()| {
                self.store
                    .set(MANIFEST_KEY, slot.manifest(count).as_bytes())
            });
        // Everything below is best effort: what is left behind is never read,
        // and a later save or clear removes it.
        if let Err(error) = written {
            self.sweep(slot, 0);
            return Err(error);
        }
        self.sweep(slot, count);
        match old {
            Some(old) => self.sweep(old, 0),
            None => {
                for other in Slot::ALL.into_iter().filter(|other| *other != slot) {
                    self.sweep(other, 0);
                }
            }
        }
        Ok(())
    }

    fn sweep(&self, slot: Slot, from: usize) {
        for index in from..MAX_CHUNKS {
            if self.store.delete(&slot.chunk_key(index)).is_err() {
                return;
            }
        }
    }

    /// Sweeps every possible chunk, so nothing survives an earlier longer or
    /// interrupted save.
    pub fn clear(&self) -> Result<(), SecretError> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        self.store.delete(MANIFEST_KEY)?;
        Slot::ALL.into_iter().try_for_each(|slot| {
            (0..MAX_CHUNKS).try_for_each(|index| self.store.delete(&slot.chunk_key(index)))
        })
    }

    pub fn load(&self) -> Result<Option<Vec<u8>>, SecretError> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(manifest) = self.store.get(MANIFEST_KEY)? else {
            return Ok(None);
        };
        let Some((slot, count)) = Slot::read(&manifest) else {
            return Ok(None);
        };
        let mut secret = Vec::new();
        for index in 0..count {
            match self.store.get(&slot.chunk_key(index))? {
                Some(chunk) => secret.extend(chunk),
                None => return Ok(None),
            }
        }
        Ok(Some(secret))
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod fake {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use super::*;

    /// An in-memory store with the Windows size limit. Clones share entries.
    #[derive(Debug, Clone, Default)]
    pub struct MemoryStore {
        pub entries: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
        /// Writing this key fails, while everything else works.
        pub fail_set_of: Arc<Mutex<Option<String>>>,
        /// How many more writes and deletes succeed before the store fails, as
        /// if the process had been killed. `None` means no limit.
        pub changes_left: Arc<Mutex<Option<usize>>>,
        /// While set, every read fails.
        pub fail_get: Arc<Mutex<bool>>,
    }

    impl MemoryStore {
        pub fn keys(&self) -> Vec<String> {
            self.entries.lock().unwrap().keys().cloned().collect()
        }

        fn change(&self) -> Result<(), SecretError> {
            match self.changes_left.lock().unwrap().as_mut() {
                Some(0) => Err(SecretError::Store),
                Some(left) => {
                    *left -= 1;
                    Ok(())
                }
                None => Ok(()),
            }
        }
    }

    impl SecretStore for MemoryStore {
        fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
            if *self.fail_get.lock().unwrap() {
                return Err(SecretError::Store);
            }
            Ok(self.entries.lock().unwrap().get(key).cloned())
        }

        fn set(&self, key: &str, value: &[u8]) -> Result<(), SecretError> {
            self.change()?;
            if self.fail_set_of.lock().unwrap().as_deref() == Some(key) {
                return Err(SecretError::Store);
            }
            if value.len() > MAX_ENTRY_BYTES {
                return Err(SecretError::Store);
            }
            self.entries
                .lock()
                .unwrap()
                .insert(key.to_owned(), value.to_vec());
            Ok(())
        }

        fn delete(&self, key: &str) -> Result<(), SecretError> {
            self.change()?;
            self.entries.lock().unwrap().remove(key);
            Ok(())
        }
    }

    /// Bytes that differ from chunk to chunk, so a mix-up shows.
    pub fn secret(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|at| seed.wrapping_add((at % 251) as u8))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{fake::*, *};

    #[test]
    fn round_trips_a_secret_larger_than_one_credential() {
        let store = MemoryStore::default();
        let vault = ChunkedSecret::new(store.clone());
        let large = secret(3 * MAX_ENTRY_BYTES + 7, 1);

        vault.save(&large).unwrap();

        assert!(vault.load() == Ok(Some(large)), "the secret changed");
        assert_eq!(
            store.keys(),
            [
                "chunk-0-0",
                "chunk-0-1",
                "chunk-0-2",
                "chunk-0-3",
                "manifest"
            ]
        );
    }

    /// A save killed after any number of writes and deletes reads as exactly
    /// the old secret or exactly the new one: never a mix, never nothing.
    #[test]
    fn an_interrupted_save_reads_as_the_old_secret_or_the_new_one() {
        let sizes = [
            (3 * MAX_ENTRY_BYTES, 2 * MAX_ENTRY_BYTES),
            (40, 5 * MAX_ENTRY_BYTES),
            (MAX_CHUNKS * MAX_ENTRY_BYTES, 40),
        ];
        // How many saves came before, so that each slot is the target once.
        for earlier in [1, 2] {
            for (old_len, new_len) in sizes {
                let old = secret(old_len, 1);
                let new = secret(new_len, 101);
                let ops = {
                    let store = MemoryStore::default();
                    let vault = ChunkedSecret::new(store.clone());
                    for _ in 0..earlier {
                        vault.save(&old).unwrap();
                    }
                    *store.changes_left.lock().unwrap() = Some(usize::MAX);
                    vault.save(&new).unwrap();
                    usize::MAX - store.changes_left.lock().unwrap().unwrap()
                };
                for changes in 0..=ops {
                    let store = MemoryStore::default();
                    let vault = ChunkedSecret::new(store.clone());
                    for _ in 0..earlier {
                        vault.save(&old).unwrap();
                    }
                    *store.changes_left.lock().unwrap() = Some(changes);

                    let saved = vault.save(&new);

                    let loaded = vault.load().unwrap();
                    let case = format!("{old_len} -> {new_len}, changes: {changes}");
                    if saved.is_ok() {
                        assert!(loaded.as_ref() == Some(&new), "{case}");
                    } else {
                        assert!(loaded.as_ref() == Some(&old), "{case}");
                    }
                    if changes == ops {
                        assert!(loaded.as_ref() == Some(&new), "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_secret_saved_before_there_were_slots_is_read_and_then_replaced() {
        let store = MemoryStore::default();
        let old = secret(MAX_ENTRY_BYTES + 7, 1);
        for (index, chunk) in old.chunks(MAX_ENTRY_BYTES).enumerate() {
            store.set(&format!("chunk-{index}"), chunk).unwrap();
        }
        store.set("manifest", b"2").unwrap();
        let vault = ChunkedSecret::new(store.clone());
        assert!(vault.load() == Ok(Some(old)));

        let new = secret(40, 101);
        vault.save(&new).unwrap();

        assert!(vault.load() == Ok(Some(new)));
        assert_eq!(store.keys(), ["chunk-0-0", "manifest"]);
    }

    #[test]
    fn a_failed_commit_keeps_the_old_secret() {
        let store = MemoryStore::default();
        let vault = ChunkedSecret::new(store.clone());
        let old = secret(40, 1);
        vault.save(&old).unwrap();
        *store.fail_set_of.lock().unwrap() = Some("manifest".to_owned());

        let saved = vault.save(&secret(40, 101));

        assert_eq!(saved, Err(SecretError::Store));
        assert!(vault.load() == Ok(Some(old)));
        assert_eq!(store.keys(), ["chunk-0-0", "manifest"]);
    }

    #[test]
    fn refuses_an_oversized_secret_and_keeps_the_old_one() {
        let store = MemoryStore::default();
        let vault = ChunkedSecret::new(store.clone());
        let old = secret(40, 1);
        vault.save(&old).unwrap();

        let saved = vault.save(&secret(MAX_CHUNKS * MAX_ENTRY_BYTES + 1, 101));

        assert_eq!(saved, Err(SecretError::TooLarge));
        assert!(vault.load() == Ok(Some(old)));
        assert_eq!(store.keys(), ["chunk-0-0", "manifest"]);
    }

    #[test]
    fn accepts_the_largest_secret() {
        let vault = ChunkedSecret::new(MemoryStore::default());
        let largest = secret(MAX_CHUNKS * MAX_ENTRY_BYTES, 1);

        vault.save(&largest).unwrap();

        assert!(vault.load() == Ok(Some(largest)));
    }

    #[test]
    fn clear_removes_every_entry() {
        let store = MemoryStore::default();
        let vault = ChunkedSecret::new(store.clone());
        // A smaller secret after a larger one must not hide the larger one's chunks.
        vault.save(&secret(5 * MAX_ENTRY_BYTES, 1)).unwrap();
        vault.save(&secret(40, 101)).unwrap();

        vault.clear().unwrap();
        vault.clear().unwrap();

        assert_eq!(store.keys(), Vec::<String>::new());
        assert_eq!(vault.load(), Ok(None));
    }

    #[test]
    fn clear_removes_what_an_interrupted_save_left() {
        let store = MemoryStore::default();
        let vault = ChunkedSecret::new(store.clone());
        // The manifest delete and two chunks, then nothing more.
        *store.changes_left.lock().unwrap() = Some(3);
        assert!(vault.save(&secret(5 * MAX_ENTRY_BYTES, 1)).is_err());
        *store.changes_left.lock().unwrap() = None;

        vault.clear().unwrap();

        assert_eq!(store.keys(), Vec::<String>::new());
    }

    #[test]
    fn a_failed_write_leaves_nothing_behind() {
        let store = MemoryStore::default();
        let vault = ChunkedSecret::new(store.clone());
        *store.fail_set_of.lock().unwrap() = Some("chunk-0-1".to_owned());

        let saved = vault.save(&secret(3 * MAX_ENTRY_BYTES, 1));

        assert_eq!(saved, Err(SecretError::Store));
        assert_eq!(store.keys(), Vec::<String>::new());
    }

    /// Writes fake bytes to the real Credential Manager under a self-test name,
    /// then removes them. Run by hand: `cargo test -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore = "touches the real Windows Credential Manager"]
    fn real_credential_manager_round_trip() {
        const SERVICE: &str = "lumen-selftest";
        let vault = ChunkedSecret::new(WindowsStore::new(SERVICE));
        let large = secret(3 * MAX_ENTRY_BYTES + 7, 1);
        vault.clear().unwrap();

        vault.save(&large).unwrap();
        let loaded = vault.load();
        let persistence = ["chunk-0-0", "manifest"].map(|key| {
            let entry = WindowsStore::new(SERVICE).entry(key).unwrap();
            entry.get_attributes().unwrap()["persistence"].clone()
        });
        vault.clear().unwrap();

        assert!(loaded == Ok(Some(large)));
        assert_eq!(persistence, ["Local", "Local"]);
        assert_eq!(vault.load(), Ok(None));
    }
}
