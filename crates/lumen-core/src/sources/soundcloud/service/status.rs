use serde::Serialize;

use crate::sources::youtube::{AccountStatus, GateView};

/// All the UI may know. The wire shape is mirrored in `src/lib/ipc.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Rises with every change, so an older one can be dropped.
    pub revision: u64,
    pub account: AccountStatus,
    /// Who is signed in, once SoundCloud has said.
    pub name: Option<String>,
    /// Whether the sign-in is being checked.
    pub checking: bool,
    /// Why the latest check or sign-in failed. A fixed text.
    pub problem: Option<String>,
    pub gate: GateView,
}

/// One opening of the login window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoginAttempt(pub(super) u64);
