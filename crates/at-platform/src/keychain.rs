//! Store one master key per profile in the user's local Keychain.
//! SQLite contains only a versioned random account identifier.
use std::{
    ffi::{c_char, c_void},
    ptr::{null, null_mut},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProtectionError;

type Ref = *const c_void;
const PREFIX: &[u8] = b"ATK1";
const UTF8: u32 = 0x08000100;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecRandomCopyBytes(rng: Ref, count: usize, bytes: *mut u8) -> i32;
    fn SecItemDelete(query: Ref) -> i32;
    fn SecItemAdd(attributes: Ref, result: *mut Ref) -> i32;
    fn SecItemCopyMatching(query: Ref, result: *mut Ref) -> i32;
    static kSecClass: Ref;
    static kSecClassGenericPassword: Ref;
    static kSecAttrAccount: Ref;
    static kSecAttrService: Ref;
    static kSecValueData: Ref;
    static kSecReturnData: Ref;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: Ref);
    fn CFGetTypeID(value: Ref) -> usize;
    fn CFStringCreateWithCString(allocator: Ref, text: *const c_char, encoding: u32) -> Ref;
    fn CFDataCreate(allocator: Ref, bytes: *const u8, count: isize) -> Ref;
    fn CFDataGetTypeID() -> usize;
    fn CFDataGetLength(data: Ref) -> isize;
    fn CFDataGetBytePtr(data: Ref) -> *const u8;
    fn CFDictionaryCreate(
        allocator: Ref,
        keys: *const Ref,
        values: *const Ref,
        count: isize,
        key_callbacks: Ref,
        value_callbacks: Ref,
    ) -> Ref;
    static kCFBooleanTrue: Ref;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
}

struct Owned(Ref);
impl Owned {
    // Only called with create/copy results owned by this module.
    fn new(ptr: Ref) -> Result<Self, ProtectionError> {
        if ptr.is_null() {
            Err(ProtectionError)
        } else {
            Ok(Self(ptr))
        }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: exactly one release for each non-null owned reference.
        unsafe { CFRelease(self.0) }
    }
}

fn query(
    account: &[u8; 16],
    secret: Option<&[u8; 32]>,
    deleting: bool,
) -> Result<Owned, ProtectionError> {
    let name = std::ffi::CString::new(format!("{:032x}", u128::from_be_bytes(*account)))
        .map_err(|_| ProtectionError)?;
    // SAFETY: all strings are terminated. CFData copies exactly 32 live bytes.
    // The CF type callbacks retain the objects for the dictionary's lifetime.
    unsafe {
        let service = Owned::new(CFStringCreateWithCString(
            null(),
            c"AigisType.AT2.profile.v1".as_ptr(),
            UTF8,
        ))?;
        let account = Owned::new(CFStringCreateWithCString(null(), name.as_ptr(), UTF8))?;
        let data;
        let (key, value) = if let Some(bytes) = secret {
            data = Owned::new(CFDataCreate(null(), bytes.as_ptr(), 32))?;
            (kSecValueData, data.0)
        } else {
            (kSecReturnData, kCFBooleanTrue)
        };
        let keys = [kSecClass, kSecAttrService, kSecAttrAccount, key];
        let values = [kSecClassGenericPassword, service.0, account.0, value];
        Owned::new(CFDictionaryCreate(
            null(),
            keys.as_ptr(),
            values.as_ptr(),
            if deleting { 3 } else { 4 },
            (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
            (&raw const kCFTypeDictionaryValueCallBacks).cast(),
        ))
    }
}

#[cfg(test)]
#[test]
fn discard_only_the_new_uncommitted_item() {
    let first = protect_current_user(&[1; 32]).unwrap();
    let second = protect_current_user(&[2; 32]).unwrap();
    assert!(discard_uncommitted(&first[..12]).is_err());
    discard_uncommitted(&first).unwrap();
    let mut out = [0; 32];
    assert!(unprotect_current_user(&first, &mut out).is_err());
    unprotect_current_user(&second, &mut out).unwrap();
    assert_eq!(out, [2; 32]);
    discard_uncommitted(&second).unwrap();
}

pub fn protect_current_user(master: &[u8]) -> Result<Vec<u8>, ProtectionError> {
    let master = master.try_into().map_err(|_| ProtectionError)?;
    let mut account = [0; 16];
    // SAFETY: the destination covers count bytes. A duplicate item is never overwritten.
    if unsafe { SecRandomCopyBytes(null(), account.len(), account.as_mut_ptr()) } != 0 {
        return Err(ProtectionError);
    }
    let attrs = query(&account, Some(master), false)?;
    // SAFETY: a live attributes dictionary, no returned item requested.
    if unsafe { SecItemAdd(attrs.0, null_mut()) } != 0 {
        return Err(ProtectionError);
    }
    Ok([PREFIX, &account].concat())
}

/// Only for a fresh SecItemAdd whose database transaction did not commit.
/// Never remove a persisted item's key, which may also protect backups.
pub fn discard_uncommitted(wrapped: &[u8]) -> Result<(), ProtectionError> {
    let account = wrapped
        .strip_prefix(PREFIX)
        .and_then(|id| id.try_into().ok())
        .ok_or(ProtectionError)?;
    let attrs = query(account, None, true)?;
    // SAFETY: the class, service and full random account strictly scope this deletion.
    if unsafe { SecItemDelete(attrs.0) } != 0 {
        return Err(ProtectionError);
    }
    Ok(())
}

pub fn unprotect_current_user(wrapped: &[u8], master: &mut [u8]) -> Result<(), ProtectionError> {
    if master.len() != 32 {
        return Err(ProtectionError);
    }
    let account = wrapped
        .strip_prefix(PREFIX)
        .and_then(|id| id.try_into().ok())
        .ok_or(ProtectionError)?;
    let attrs = query(account, None, false)?;
    let mut result = null();
    // SAFETY: the single-item query requests data only. Validate the returned
    // type, length and pointer before copying into the caller's secret buffer.
    unsafe {
        if SecItemCopyMatching(attrs.0, &mut result) != 0 {
            return Err(ProtectionError);
        }
        let data = Owned::new(result)?;
        if CFGetTypeID(data.0) != CFDataGetTypeID() || CFDataGetLength(data.0) != 32 {
            return Err(ProtectionError);
        }
        let bytes = CFDataGetBytePtr(data.0);
        if bytes.is_null() {
            return Err(ProtectionError);
        }
        std::ptr::copy_nonoverlapping(bytes, master.as_mut_ptr(), 32);
    }
    Ok(())
}
