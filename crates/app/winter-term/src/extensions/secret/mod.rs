//! Extensions' secrets, kept in the system's secret store: the Secret
//! Service (GNOME Keyring, KWallet) on Linux, the Keychain on macOS, the
//! Credential Manager on Windows. Never in a file, and never handed to the
//! extension: Winter puts them in the requests that name them.
//!
//! Each is filed as `<extension>-<key>` under the service
//! `winter-terminal`, so one extension never reaches another's. Each store
//! files it as the `keyring` crate did, so secrets kept before Winter spoke
//! to the stores itself are still found.

#[cfg(windows)]
mod credentials;
#[cfg(target_os = "macos")]
mod keychain;
#[cfg(all(unix, not(target_os = "macos")))]
mod secret_service;

#[cfg(windows)]
use credentials as store;
#[cfg(target_os = "macos")]
use keychain as store;
#[cfg(all(unix, not(target_os = "macos")))]
use secret_service as store;

// ========================================================================
// Constants
// ========================================================================

/// The service Winter's secrets are filed under.
const SERVICE: &str = "winter-terminal";

// ========================================================================
// Functions
// ========================================================================

/// The secret `key` of `extension`, when one is kept.
pub(crate) fn get(extension: &str, key: &str) -> Option<String> {
    let kept = store::read(SERVICE, &account(extension, key)).ok()??;
    let kept = kept.trim();
    (!kept.is_empty()).then(|| kept.to_string())
}

/// Keep `value` as the secret `key` of `extension`, or forget the one kept
/// when it is blank.
pub(crate) fn set(extension: &str, key: &str, value: &str) -> Result<(), String> {
    let account = account(extension, key);
    let value = value.trim();
    let done = match value.is_empty() {
        true => store::delete(SERVICE, &account),
        false => store::write(SERVICE, &account, value),
    };
    done.map_err(|e| format!("the system's secret store refused: {e}"))
}

/// The account `extension`'s secret `key` is filed as.
fn account(extension: &str, key: &str) -> String {
    format!("{extension}-{key}")
}
