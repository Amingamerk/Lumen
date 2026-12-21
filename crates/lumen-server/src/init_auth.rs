//! `lumen-server init-auth`: stores the OpenSubsonic credential. The secret
//! comes from the environment or stdin, never from arguments, so it stays out
//! of `ps`. The password is never logged.

use std::io::BufRead;
use std::sync::Arc;

use lumen_core::secrets::SecretStore;

use crate::auth::{Credential, SecretStoreAuth};

pub const USERNAME_ENV: &str = "LUMEN_USERNAME";
pub const PASSWORD_ENV: &str = "LUMEN_PASSWORD";

#[derive(Debug, thiserror::Error)]
pub enum InitAuthError {
    #[error("the username is empty")]
    EmptyUsername,
    #[error("the password is empty")]
    EmptyPassword,
    #[error("reading stdin failed: {0}")]
    Input(#[from] std::io::Error),
    #[error("storing the credential failed: {0}")]
    Store(#[from] lumen_core::secrets::SecretError),
}

fn strip_eol(mut line: String) -> String {
    while line.ends_with('\n') || line.ends_with('\r') {
        line.pop();
    }
    line
}

/// Username and password from the environment, falling back to one line each
/// on `input` (username first). Both must be non-empty.
pub fn read_credential(
    env: impl Fn(&str) -> Option<String>,
    input: &mut impl BufRead,
) -> Result<Credential, InitAuthError> {
    let mut line = |name: &str| -> Result<String, InitAuthError> {
        if let Some(value) = env(name) {
            return Ok(value);
        }
        let mut text = String::new();
        input.read_line(&mut text)?;
        Ok(strip_eol(text))
    };
    let username = line(USERNAME_ENV)?.trim().to_owned();
    if username.is_empty() {
        return Err(InitAuthError::EmptyUsername);
    }
    let password = line(PASSWORD_ENV)?;
    if password.is_empty() {
        return Err(InitAuthError::EmptyPassword);
    }
    Ok(Credential { username, password })
}

/// Writes the credential into `store`.
pub fn store_credential<S: SecretStore>(
    store: Arc<S>,
    credential: &Credential,
) -> Result<(), InitAuthError> {
    SecretStoreAuth::new(store).save(credential)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthProvider;
    use lumen_core::secrets::fake::MemoryStore;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn reads_both_lines_from_stdin() {
        let mut input = "amin\r\nsesame\n".as_bytes();
        let cred = read_credential(no_env, &mut input).unwrap();
        assert_eq!(cred.username, "amin");
        assert_eq!(cred.password, "sesame");
    }

    #[test]
    fn env_wins_over_stdin() {
        let env = |key: &str| match key {
            USERNAME_ENV => Some("amin".to_owned()),
            PASSWORD_ENV => Some("from env".to_owned()),
            _ => None,
        };
        let mut input = "".as_bytes();
        let cred = read_credential(env, &mut input).unwrap();
        assert_eq!(cred.password, "from env");
    }

    #[test]
    fn rejects_empty_values() {
        let mut input = "\nsesame\n".as_bytes();
        assert!(matches!(
            read_credential(no_env, &mut input),
            Err(InitAuthError::EmptyUsername)
        ));
        let mut input = "amin\n\n".as_bytes();
        assert!(matches!(
            read_credential(no_env, &mut input),
            Err(InitAuthError::EmptyPassword)
        ));
        let mut input = "amin\n".as_bytes();
        assert!(matches!(
            read_credential(no_env, &mut input),
            Err(InitAuthError::EmptyPassword)
        ));
    }

    #[test]
    fn stores_credential_the_server_reads_back() {
        let store = Arc::new(MemoryStore::default());
        let cred = Credential {
            username: "amin".into(),
            password: "sesame".into(),
        };
        store_credential(store.clone(), &cred).unwrap();
        assert_eq!(SecretStoreAuth::new(store).credential(), Some(cred));
    }
}
