//! AEAD-encrypted file-backed [`SecretStore`] for headless Unix hosts where
//! Windows Credential Manager and D-Bus `secret-service` are unavailable.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

use super::{SecretError, SecretStore};

/// Header prefix identifying version 1 of the encrypted secret file format.
const MAGIC: &[u8; 5] = b"LSEC1";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const CREDENTIAL_NAME: &str = "lumen-master-key";

type SecretMap = BTreeMap<String, BTreeMap<String, Vec<u8>>>;

/// Encrypted file-backed secret store (`0600` permissions, atomic rename).
///
/// The master key comes from systemd `LoadCredential=lumen-master-key:...`
/// (`$CREDENTIALS_DIRECTORY/lumen-master-key`) or an explicit `0600` key file.
#[derive(Clone)]
pub struct EncryptedFileStore {
    service: String,
    file_path: PathBuf,
    key: [u8; KEY_LEN],
    lock: Arc<Mutex<()>>,
}

impl EncryptedFileStore {
    /// Creates a store using an explicit 32-byte master key.
    pub fn new(service: impl Into<String>, file_path: PathBuf, key: [u8; KEY_LEN]) -> Self {
        Self {
            service: service.into(),
            file_path,
            key,
            lock: Arc::new(Mutex::new(())),
        }
    }

    /// Loads the master key from `$CREDENTIALS_DIRECTORY/lumen-master-key`
    /// (provided by systemd `LoadCredential=`).
    pub fn from_systemd_credential(
        service: impl Into<String>,
        file_path: PathBuf,
    ) -> Result<Self, SecretError> {
        let dir = std::env::var_os("CREDENTIALS_DIRECTORY").ok_or(SecretError::Store)?;
        let key_path = PathBuf::from(dir).join(CREDENTIAL_NAME);
        let bytes = fs::read(&key_path).map_err(|_| SecretError::Store)?;
        let key = decode_key(&bytes)?;
        Ok(Self::new(service, file_path, key))
    }

    /// Loads the master key from a local key file. Refuses files readable or
    /// writable by group or others (`mode & 0o077 != 0`).
    pub fn from_key_file(
        service: impl Into<String>,
        file_path: PathBuf,
        key_path: &Path,
    ) -> Result<Self, SecretError> {
        let mode = fs::metadata(key_path)
            .map_err(|_| SecretError::Store)?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(SecretError::Store);
        }
        let bytes = fs::read(key_path).map_err(|_| SecretError::Store)?;
        let key = decode_key(&bytes)?;
        Ok(Self::new(service, file_path, key))
    }

    fn cipher(&self) -> ChaCha20Poly1305 {
        ChaCha20Poly1305::new(Key::from_slice(&self.key))
    }

    fn read_map(&self) -> Result<SecretMap, SecretError> {
        let raw = match fs::read(&self.file_path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(SecretMap::new());
            }
            Err(_) => return Err(SecretError::Store),
        };
        if raw.len() < MAGIC.len() + NONCE_LEN || &raw[..MAGIC.len()] != MAGIC {
            return Err(SecretError::Store);
        }
        let nonce_start = MAGIC.len();
        let ct_start = nonce_start + NONCE_LEN;
        let nonce = Nonce::from_slice(&raw[nonce_start..ct_start]);
        let plaintext = self
            .cipher()
            .decrypt(nonce, &raw[ct_start..])
            .map_err(|_| SecretError::Store)?;
        serde_json::from_slice(&plaintext).map_err(|_| SecretError::Store)
    }

    fn write_map(&self, map: &SecretMap) -> Result<(), SecretError> {
        let plaintext = serde_json::to_vec(map).map_err(|_| SecretError::Store)?;
        let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
        let ciphertext = self
            .cipher()
            .encrypt(&nonce, plaintext.as_slice())
            .map_err(|_| SecretError::Store)?;

        let mut blob = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ciphertext.len());
        blob.extend_from_slice(MAGIC);
        blob.extend_from_slice(nonce.as_slice());
        blob.extend_from_slice(&ciphertext);

        let parent = self.file_path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|_| SecretError::Store)?;

        let tmp_path = parent.join(format!(
            ".{}.tmp-{}",
            self.file_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("secrets"),
            std::process::id()
        ));

        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp_path)
            .map_err(|_| SecretError::Store)?;
        if file
            .write_all(&blob)
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(&tmp_path, &self.file_path))
            .is_err()
        {
            let _ = fs::remove_file(&tmp_path);
            return Err(SecretError::Store);
        }
        Ok(())
    }
}

impl SecretStore for EncryptedFileStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let map = self.read_map()?;
        Ok(map
            .get(&self.service)
            .and_then(|entries| entries.get(key))
            .cloned())
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), SecretError> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut map = self.read_map()?;
        map.entry(self.service.clone())
            .or_default()
            .insert(key.to_owned(), value.to_vec());
        self.write_map(&map)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut map = self.read_map()?;
        if let Some(entries) = map.get_mut(&self.service) {
            entries.remove(key);
            if entries.is_empty() {
                map.remove(&self.service);
            }
            self.write_map(&map)?;
        }
        Ok(())
    }
}

/// Decodes a 32-byte master key from raw bytes, trimmed 64-char hex, or
/// trimmed standard base64.
fn decode_key(raw: &[u8]) -> Result<[u8; KEY_LEN], SecretError> {
    if raw.len() == KEY_LEN {
        let mut key = [0u8; KEY_LEN];
        key.copy_from_slice(raw);
        return Ok(key);
    }
    let text = std::str::from_utf8(raw)
        .map_err(|_| SecretError::Store)?
        .trim();
    if text.len() == KEY_LEN * 2 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut key = [0u8; KEY_LEN];
        for i in 0..KEY_LEN {
            key[i] =
                u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|_| SecretError::Store)?;
        }
        return Ok(key);
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| SecretError::Store)?;
    if decoded.len() == KEY_LEN {
        let mut key = [0u8; KEY_LEN];
        key.copy_from_slice(&decoded);
        return Ok(key);
    }
    Err(SecretError::Store)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key(byte: u8) -> [u8; KEY_LEN] {
        [byte; KEY_LEN]
    }

    #[test]
    fn round_trips_overwrites_and_deletes_with_0600_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.enc");
        let store = EncryptedFileStore::new("youtube", path.clone(), test_key(7));

        assert_eq!(store.get("missing"), Ok(None));
        assert_eq!(store.delete("missing"), Ok(()));

        store.set("manifest", b"hello-secret").unwrap();
        assert_eq!(store.get("manifest"), Ok(Some(b"hello-secret".to_vec())));

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        // Plaintext secret bytes must not appear in the encrypted file.
        let raw = fs::read(&path).unwrap();
        assert!(
            !raw.windows(b"hello-secret".len())
                .any(|window| window == b"hello-secret")
        );

        store.set("manifest", b"updated").unwrap();
        assert_eq!(store.get("manifest"), Ok(Some(b"updated".to_vec())));

        store.delete("manifest").unwrap();
        assert_eq!(store.get("manifest"), Ok(None));
    }

    #[test]
    fn isolates_services_sharing_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.enc");
        let key = test_key(9);
        let yt = EncryptedFileStore::new("youtube", path.clone(), key);
        let sc = EncryptedFileStore::new("soundcloud", path, key);

        yt.set("k", b"yt-val").unwrap();
        sc.set("k", b"sc-val").unwrap();
        assert_eq!(yt.get("k"), Ok(Some(b"yt-val".to_vec())));
        assert_eq!(sc.get("k"), Ok(Some(b"sc-val".to_vec())));

        yt.delete("k").unwrap();
        assert_eq!(yt.get("k"), Ok(None));
        assert_eq!(sc.get("k"), Ok(Some(b"sc-val".to_vec())));
    }

    #[test]
    fn rejects_wrong_key_and_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.enc");
        let store = EncryptedFileStore::new("youtube", path.clone(), test_key(1));
        store.set("k", b"secret").unwrap();

        let wrong = EncryptedFileStore::new("youtube", path.clone(), test_key(2));
        assert_eq!(wrong.get("k"), Err(SecretError::Store));

        let mut raw = fs::read(&path).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xff;
        fs::write(&path, &raw).unwrap();
        assert_eq!(store.get("k"), Err(SecretError::Store));

        fs::write(&path, b"not-valid").unwrap();
        assert_eq!(store.get("k"), Err(SecretError::Store));
    }

    #[test]
    fn loads_raw_hex_and_base64_key_files_and_rejects_open_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let store_path = dir.path().join("secrets.enc");

        let raw_key_path = dir.path().join("raw.key");
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&raw_key_path)
            .unwrap();
        f.write_all(&test_key(0xab)).unwrap();
        drop(f);
        let raw_store =
            EncryptedFileStore::from_key_file("svc", store_path.clone(), &raw_key_path).unwrap();
        raw_store.set("a", b"1").unwrap();

        let hex_key_path = dir.path().join("hex.key");
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&hex_key_path)
            .unwrap();
        writeln!(f, "{}", "ab".repeat(KEY_LEN)).unwrap();
        drop(f);
        let hex_store =
            EncryptedFileStore::from_key_file("svc", store_path.clone(), &hex_key_path).unwrap();
        assert_eq!(hex_store.get("a"), Ok(Some(b"1".to_vec())));

        let b64_key_path = dir.path().join("b64.key");
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&b64_key_path)
            .unwrap();
        let encoded = base64::engine::general_purpose::STANDARD.encode(test_key(0xab));
        writeln!(f, "{encoded}").unwrap();
        drop(f);
        let b64_store =
            EncryptedFileStore::from_key_file("svc", store_path.clone(), &b64_key_path).unwrap();
        assert_eq!(b64_store.get("a"), Ok(Some(b"1".to_vec())));

        fs::set_permissions(&raw_key_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(EncryptedFileStore::from_key_file("svc", store_path, &raw_key_path).is_err());
    }
}
