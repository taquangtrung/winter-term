//! The Windows Credential Manager.
//!
//! A secret is a generic credential named `<account>.<service>`, its user
//! the account and its password the text in UTF-16, kept for the user on
//! every machine they sign in to.

// TODO(windows): compile-checked only; untested on Windows.

use std::iter;
use std::ptr;
use std::slice;

use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
use windows_sys::Win32::Security::Credentials::{
    CRED_PERSIST_ENTERPRISE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};

// ========================================================================
// Functions
// ========================================================================

/// The secret filed as `account` of `service`, `None` when none is.
pub(super) fn read(service: &str, account: &str) -> Result<Option<String>, String> {
    let target = wide(&target(service, account));
    let mut credential: *mut CREDENTIALW = ptr::null_mut();
    // SAFETY: `target` is a NUL-terminated UTF-16 string that outlives the
    // call, and `credential` is a valid place for the pointer it writes.
    let found = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) };
    if found == 0 {
        return match last_error() {
            ERROR_NOT_FOUND => Ok(None),
            code => Err(format!("error {code}")),
        };
    }
    // SAFETY: the call succeeded, so `credential` points at a credential
    // whose blob holds `CredentialBlobSize` bytes; it stays alive until the
    // `CredFree` below.
    let blob = unsafe {
        let credential = &*credential;
        match credential.CredentialBlobSize {
            0 => Vec::new(),
            size => slice::from_raw_parts(credential.CredentialBlob, size as usize).to_vec(),
        }
    };
    // SAFETY: `credential` came from `CredReadW` and is freed once.
    unsafe { CredFree(credential.cast()) };
    let units: Vec<u16> = blob
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16(&units)
        .map(Some)
        .map_err(|_| "the secret is not text".to_string())
}

/// Files `value` as `account` of `service`, in place of any kept.
pub(super) fn write(service: &str, account: &str, value: &str) -> Result<(), String> {
    let mut target = wide(&target(service, account));
    let mut user = wide(account);
    let mut blob: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let size = u32::try_from(blob.len()).map_err(|_| "the secret is too long".to_string())?;
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlobSize: size,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_ENTERPRISE,
        UserName: user.as_mut_ptr(),
        ..Default::default()
    };
    // SAFETY: every pointer in `credential` points into a buffer above that
    // outlives the call, which only reads them.
    match unsafe { CredWriteW(&credential, 0) } {
        0 => Err(format!("error {}", last_error())),
        _ => Ok(()),
    }
}

/// Forgets the secret filed as `account` of `service`; nothing to forget
/// is no error.
pub(super) fn delete(service: &str, account: &str) -> Result<(), String> {
    let target = wide(&target(service, account));
    // SAFETY: `target` is a NUL-terminated UTF-16 string that outlives the
    // call.
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 {
        return Ok(());
    }
    match last_error() {
        ERROR_NOT_FOUND => Ok(()),
        code => Err(format!("error {code}")),
    }
}

/// The name the credential for `account` of `service` goes by.
fn target(service: &str, account: &str) -> String {
    format!("{account}.{service}")
}

/// `text` as a NUL-terminated UTF-16 string.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(iter::once(0)).collect()
}

/// The error the last failed call on this thread set.
fn last_error() -> u32 {
    // SAFETY: takes no arguments and reads only this thread's error code.
    unsafe { GetLastError() }
}
