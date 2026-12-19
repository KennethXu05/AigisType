use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    slice,
    sync::atomic::{compiler_fence, Ordering},
};

const UI_FORBIDDEN: u32 = 1;
const MAX_ENVELOPE: usize = 16_384;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProtectionError;

#[repr(C)]
struct Blob {
    size: u32,
    data: *mut u8,
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(
        input: *const Blob,
        description: *const u16,
        entropy: *const Blob,
        reserved: *mut c_void,
        prompt: *mut c_void,
        flags: u32,
        output: *mut Blob,
    ) -> i32;
    fn CryptUnprotectData(
        input: *const Blob,
        description: *mut *mut u16,
        entropy: *const Blob,
        reserved: *mut c_void,
        prompt: *mut c_void,
        flags: u32,
        output: *mut Blob,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}

struct LocalBlob(Blob);

impl LocalBlob {
    fn empty() -> Self {
        Self(Blob {
            size: 0,
            data: null_mut(),
        })
    }

    fn bytes(&self) -> Result<&[u8], ProtectionError> {
        let len = self.0.size as usize;
        if self.0.data.is_null() || !(1..=MAX_ENVELOPE).contains(&len) {
            return Err(ProtectionError);
        }
        // SAFETY: DPAPI allocated and filled this output buffer for the length it returned.
        Ok(unsafe { slice::from_raw_parts(self.0.data, len) })
    }
}

impl Drop for LocalBlob {
    fn drop(&mut self) {
        if !self.0.data.is_null() {
            // SAFETY: this is our exclusive DPAPI-owned output, to be returned with LocalFree.
            unsafe {
                for i in 0..self.0.size as usize {
                    self.0.data.add(i).write_volatile(0);
                }
                compiler_fence(Ordering::SeqCst);
                LocalFree(self.0.data.cast());
            }
        }
    }
}

fn borrowed(bytes: &[u8]) -> Result<Blob, ProtectionError> {
    if !(1..=MAX_ENVELOPE).contains(&bytes.len()) {
        return Err(ProtectionError);
    }
    // DATA_BLOB has a mutable member in the ABI. Both DPAPI calls read the input blob.
    Ok(Blob {
        size: bytes.len() as u32,
        data: bytes.as_ptr().cast_mut(),
    })
}

pub fn protect_current_user(master: &[u8]) -> Result<Vec<u8>, ProtectionError> {
    if master.len() != 32 {
        return Err(ProtectionError);
    }
    let input = borrowed(master)?;
    let mut output = LocalBlob::empty();
    // SAFETY: live input and output; no optional prompt, description or machine flag.
    let ok = unsafe {
        CryptProtectData(
            &input,
            null(),
            null(),
            null_mut(),
            null_mut(),
            UI_FORBIDDEN,
            &mut output.0,
        )
    };
    if ok == 0 {
        return Err(ProtectionError);
    }
    Ok(output.bytes()?.to_vec())
}

pub fn unprotect_current_user(wrapped: &[u8], master: &mut [u8]) -> Result<(), ProtectionError> {
    if master.len() != 32 {
        return Err(ProtectionError);
    }
    let input = borrowed(wrapped)?;
    let mut output = LocalBlob::empty();
    // SAFETY: live input and output; DPAPI output is wiped and freed by LocalBlob.
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            null_mut(),
            null(),
            null_mut(),
            null_mut(),
            UI_FORBIDDEN,
            &mut output.0,
        )
    };
    if ok == 0 {
        return Err(ProtectionError);
    }
    let plaintext = output.bytes()?;
    if plaintext.len() != master.len() {
        return Err(ProtectionError);
    }
    master.copy_from_slice(plaintext);
    Ok(())
}
