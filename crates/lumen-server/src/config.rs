//! Server configuration. The server binds to loopback unless the operator
//! explicitly opts in to another address.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

pub const DEFAULT_BIND: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4533);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("LUMEN_BIND is not a socket address")]
    BadBind,
    #[error("refusing to bind {0}: not loopback; set LUMEN_ALLOW_NON_LOOPBACK=1 to allow it")]
    NonLoopback(SocketAddr),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub bind: SocketAddr,
}

impl ServerConfig {
    /// Reads `LUMEN_BIND` and `LUMEN_ALLOW_NON_LOOPBACK` from the environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let bind = match get("LUMEN_BIND") {
            Some(text) => text
                .trim()
                .parse::<SocketAddr>()
                .map_err(|_| ConfigError::BadBind)?,
            None => DEFAULT_BIND,
        };
        let allow = get("LUMEN_ALLOW_NON_LOOPBACK").as_deref().map(str::trim) == Some("1");
        Self::new(bind, allow)
    }

    /// Refuses a non-loopback address unless `allow_non_loopback` is set.
    pub fn new(bind: SocketAddr, allow_non_loopback: bool) -> Result<Self, ConfigError> {
        if !bind.ip().is_loopback() && !allow_non_loopback {
            return Err(ConfigError::NonLoopback(bind));
        }
        Ok(Self { bind })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(pairs: &[(&str, &str)]) -> Result<ServerConfig, ConfigError> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        ServerConfig::from_lookup(|key| pairs.iter().find(|(k, _)| k == key).map(|p| p.1.clone()))
    }

    #[test]
    fn defaults_to_loopback_4533() {
        assert_eq!(cfg(&[]).unwrap().bind, "127.0.0.1:4533".parse().unwrap());
    }

    #[test]
    fn refuses_non_loopback_without_opt_in() {
        let err = cfg(&[("LUMEN_BIND", "0.0.0.0:4533")]).unwrap_err();
        assert!(matches!(err, ConfigError::NonLoopback(_)));
        assert!(cfg(&[("LUMEN_BIND", "192.168.1.5:4533")]).is_err());
    }

    #[test]
    fn allows_non_loopback_with_opt_in() {
        let ok = cfg(&[
            ("LUMEN_BIND", "0.0.0.0:4533"),
            ("LUMEN_ALLOW_NON_LOOPBACK", "1"),
        ])
        .unwrap();
        assert_eq!(ok.bind.port(), 4533);
    }

    #[test]
    fn accepts_ipv6_loopback_and_rejects_garbage() {
        assert!(cfg(&[("LUMEN_BIND", "[::1]:4533")]).is_ok());
        assert_eq!(
            cfg(&[("LUMEN_BIND", "nonsense")]).unwrap_err(),
            ConfigError::BadBind
        );
    }

    #[test]
    fn opt_in_must_be_exactly_one() {
        for value in ["0", "true", "yes", ""] {
            assert!(
                cfg(&[
                    ("LUMEN_BIND", "0.0.0.0:4533"),
                    ("LUMEN_ALLOW_NON_LOOPBACK", value)
                ])
                .is_err(),
                "{value:?} must not opt in"
            );
        }
    }
}
