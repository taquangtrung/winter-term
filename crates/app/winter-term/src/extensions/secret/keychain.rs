//! The macOS Keychain.
//!
//! A secret is a generic password in the user's default keychain, its
//! service and account the ones it is filed as.

// TODO(macos): compile-checked only; untested on macOS.

use std::ffi::c_void;
use std::ptr;
use std::slice;

// ========================================================================
// Constants
// ========================================================================

/// The status the Keychain answers with when no item matches.
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

// ========================================================================
// Data Structures
// ========================================================================

/// A keychain item found, released when dropped.
struct Item(*mut c_void);

// ========================================================================
// Foreign Functions
// ========================================================================

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecKeychainAddGenericPassword(
        keychain: *mut c_void,
        service_name_length: u32,
        service_name: *const u8,
        account_name_length: u32,
        account_name: *const u8,
        password_length: u32,
        password_data: *const c_void,
        item: *mut *mut c_void,
    ) -> i32;
    fn SecKeychainFindGenericPassword(
        keychain_or_array: *const c_void,
        service_name_length: u32,
        service_name: *const u8,
        account_name_length: u32,
        account_name: *const u8,
        password_length: *mut u32,
        password_data: *mut *mut c_void,
        item: *mut *mut c_void,
    ) -> i32;
    fn SecKeychainItemDelete(item: *mut c_void) -> i32;
    fn SecKeychainItemFreeContent(attributes: *mut c_void, data: *mut c_void) -> i32;
    fn SecKeychainItemModifyAttributesAndData(
        item: *mut c_void,
        attributes: *const c_void,
        length: u32,
        data: *const c_void,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

// ========================================================================
// Item Implementations
// ========================================================================

impl Drop for Item {
    fn drop(&mut self) {
        // SAFETY: the item came from the Keychain with a reference this
        // owns, released once here.
        unsafe { CFRelease(self.0) };
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The secret filed as `account` of `service`, `None` when none is.
pub(super) fn read(service: &str, account: &str) -> Result<Option<String>, String> {
    let Some((password, _item)) = find(service, account)? else {
        return Ok(None);
    };
    String::from_utf8(password)
        .map(Some)
        .map_err(|_| "the secret is not text".to_string())
}

/// Files `value` as `account` of `service`, in place of any kept.
pub(super) fn write(service: &str, account: &str, value: &str) -> Result<(), String> {
    let value_length = length(value)?;
    let status = match find(service, account)? {
        // SAFETY: `item` is a live keychain item and `value` outlives the
        // call, which copies it.
        Some((_, item)) => unsafe {
            SecKeychainItemModifyAttributesAndData(
                item.0,
                ptr::null(),
                value_length,
                value.as_ptr().cast(),
            )
        },
        // SAFETY: every buffer outlives the call and is passed with its
        // length; the null keychain is the default one, and no item is
        // asked for back.
        None => unsafe {
            SecKeychainAddGenericPassword(
                ptr::null_mut(),
                length(service)?,
                service.as_ptr(),
                length(account)?,
                account.as_ptr(),
                value_length,
                value.as_ptr().cast(),
                ptr::null_mut(),
            )
        },
    };
    checked(status)
}

/// Forgets the secret filed as `account` of `service`; nothing to forget
/// is no error.
pub(super) fn delete(service: &str, account: &str) -> Result<(), String> {
    match find(service, account)? {
        // SAFETY: `item` is a live keychain item.
        Some((_, item)) => checked(unsafe { SecKeychainItemDelete(item.0) }),
        None => Ok(()),
    }
}

/// The password filed as `account` of `service` and its item.
fn find(service: &str, account: &str) -> Result<Option<(Vec<u8>, Item)>, String> {
    let mut password_length = 0;
    let mut password: *mut c_void = ptr::null_mut();
    let mut item: *mut c_void = ptr::null_mut();
    // SAFETY: the names outlive the call and are passed with their lengths,
    // and the three out-pointers are valid places for what it writes.
    let status = unsafe {
        SecKeychainFindGenericPassword(
            ptr::null(),
            length(service)?,
            service.as_ptr(),
            length(account)?,
            account.as_ptr(),
            &mut password_length,
            &mut password,
            &mut item,
        )
    };
    if status == ERR_SEC_ITEM_NOT_FOUND {
        return Ok(None);
    }
    checked(status)?;
    let item = Item(item);
    // SAFETY: the call succeeded, so `password` holds `password_length`
    // bytes the Keychain allocated, freed once after the copy.
    let password = unsafe {
        let copy = match password_length {
            0 => Vec::new(),
            size => slice::from_raw_parts(password.cast::<u8>(), size as usize).to_vec(),
        };
        SecKeychainItemFreeContent(ptr::null_mut(), password);
        copy
    };
    Ok(Some((password, item)))
}

/// The length of `text` as the Keychain takes it.
fn length(text: &str) -> Result<u32, String> {
    u32::try_from(text.len()).map_err(|_| "the text is too long".to_string())
}

/// `status` as a result.
fn checked(status: i32) -> Result<(), String> {
    match status {
        0 => Ok(()),
        status => Err(format!("status {status}")),
    }
}
