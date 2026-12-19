use super::*;
use std::{
    cell::Cell,
    ffi::{c_char, c_int, c_void},
    ptr::{null, null_mut},
    sync::{
        atomic::{compiler_fence, Ordering},
        Mutex, OnceLock,
    },
};

pub const NONCE_BYTES: usize = 24;
pub const TAG_BYTES: usize = 16;
const MAX_FFI_BYTES: usize = 65_536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Dependency,
    Random,
    Length,
    Verification,
    Operation,
}

#[link(name = "pqmagic_std", kind = "static")]
#[cfg_attr(windows, link(name = "advapi32"))]
unsafe extern "C" {
    fn pqmagic_aigis_enc_3_std_keypair_internal(pk: *mut u8, sk: *mut u8, coins: *mut u8) -> c_int;
    fn pqmagic_aigis_enc_3_std_enc_internal(
        ct: *mut u8,
        ss: *mut u8,
        pk: *const u8,
        coins: *mut u8,
    ) -> c_int;
    fn pqmagic_aigis_enc_3_std_dec(ss: *mut u8, ct: *const u8, sk: *const u8) -> c_int;
    fn pqmagic_aigis_sig2_std_keypair_internal(pk: *mut u8, sk: *mut u8, coins: *mut u8) -> c_int;
    fn pqmagic_aigis_sig2_std_signature(
        sig: *mut u8,
        len: *mut usize,
        msg: *const u8,
        n: usize,
        ctx: *const u8,
        ctxlen: usize,
        sk: *const u8,
    ) -> c_int;
    fn pqmagic_aigis_sig2_std_verify(
        sig: *const u8,
        len: usize,
        msg: *const u8,
        n: usize,
        ctx: *const u8,
        ctxlen: usize,
        pk: *const u8,
    ) -> c_int;
}

#[cfg(windows)]
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(alg: *mut c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> c_int;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}

macro_rules! sodium_exports {
    ($($(#[$attr:meta])* $field:ident: $export:literal => unsafe extern "C" fn($($arg:ty),*) -> $ret:ty),+ $(,)?) => {
        struct Sodium { $($(#[$attr])* $field: unsafe extern "C" fn($($arg),*) -> $ret),+ }
        #[cfg(target_os = "macos")]
        #[link(name = "sodium", kind = "static")]
        unsafe extern "C" {
            $($(#[$attr])* #[link_name = $export] fn $field($(_: $arg),*) -> $ret;)+
        }
        impl Sodium {
            #[cfg(target_os = "macos")]
            fn load() -> Result<Self, Error> {
                Self { $($(#[$attr])* $field),+ }.checked()
            }

            #[cfg(windows)]
            fn resolve(module: *mut c_void) -> Result<Self, Error> {
                Ok(Self {
                    $($(#[$attr])* $field: {
                        let name = concat!($export, "\0");
                        // SAFETY: module is live and name is terminated. These signatures
                        // come from the checked, pinned libsodium 1.0.20 C headers.
                        let symbol = unsafe { GetProcAddress(module, name.as_ptr().cast()) };
                        if symbol.is_null() {
                            return Err(Error::Dependency);
                        }
                        unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) -> $ret>(symbol) }
                    }),+
                })
            }
        }
    };
}

sodium_exports! {
    init: "sodium_init" => unsafe extern "C" fn() -> c_int,
    set_rng: "randombytes_set_implementation" => unsafe extern "C" fn(*const InitRng) -> c_int,
    version: "sodium_version_string" => unsafe extern "C" fn() -> *const c_char,
    sha256: "crypto_hash_sha256" => unsafe extern "C" fn(*mut u8, *const u8, u64) -> c_int,
    #[cfg(feature = "storage")]
    hmac: "crypto_auth_hmacsha256" => unsafe extern "C" fn(*mut u8, *const u8, u64, *const u8) -> c_int,
    extract: "crypto_kdf_hkdf_sha256_extract" =>
        unsafe extern "C" fn(*mut u8, *const u8, usize, *const u8, usize) -> c_int,
    expand: "crypto_kdf_hkdf_sha256_expand" =>
        unsafe extern "C" fn(*mut u8, usize, *const c_char, usize, *const u8) -> c_int,
    seal: "crypto_aead_xchacha20poly1305_ietf_encrypt" =>
        unsafe extern "C" fn(*mut u8, *mut u64, *const u8, u64, *const u8, u64, *const u8, *const u8, *const u8) -> c_int,
    open: "crypto_aead_xchacha20poly1305_ietf_decrypt" =>
        unsafe extern "C" fn(*mut u8, *mut u64, *mut u8, *const u8, u64, *const u8, u64, *const u8, *const u8) -> c_int,
}

// The pinned Sodium build requests 16 random bytes for its allocation canary
// during synchronous initialization. Obtain them through the fallible OS API
// before calling Sodium. All protocol randomness also comes directly from the OS.
const CANARY_BYTES: usize = 16;

thread_local! {
    static INIT_ENTROPY: Cell<Option<Secret<CANARY_BYTES>>> = const { Cell::new(None) };
}

#[repr(C)]
struct InitRng {
    name: extern "C" fn() -> *const c_char,
    random: extern "C" fn() -> u32,
    stir: Option<extern "C" fn()>,
    uniform: Option<extern "C" fn(u32) -> u32>,
    buf: unsafe extern "C" fn(*mut c_void, usize),
    close: Option<extern "C" fn() -> c_int>,
}

extern "C" fn init_rng_name() -> *const c_char {
    c"system-init".as_ptr()
}

extern "C" fn unexpected_rng_call() -> u32 {
    // No exposed Sodium primitive can request additional randomness.
    std::process::abort()
}

unsafe extern "C" fn canary_buf(out: *mut c_void, len: usize) {
    let Some(entropy) = INIT_ENTROPY.with(Cell::take) else {
        std::process::abort();
    };
    if len != CANARY_BYTES || out.is_null() {
        std::process::abort();
    }
    // SAFETY: Sodium's buf callback supplies a writable len-byte output.
    unsafe { std::ptr::copy_nonoverlapping(entropy.0.as_ptr(), out.cast::<u8>(), len) };
}

static INIT_RNG: InitRng = InitRng {
    name: init_rng_name,
    random: unexpected_rng_call,
    stir: None,
    uniform: None,
    buf: canary_buf,
    close: None,
};

impl Sodium {
    #[cfg(windows)]
    fn load() -> Result<Self, Error> {
        use std::os::windows::ffi::OsStrExt;
        const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x100;
        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
        let path = std::env::current_exe()
            .map_err(|_| Error::Dependency)?
            .with_file_name("libsodium.dll");
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: absolute, terminated executable-relative path. The P1 staging
        // script verifies this DLL before copying it beside the executable.
        let module = unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return Err(Error::Dependency);
        }
        let lib = Self::resolve(module).and_then(Self::checked);
        if lib.is_err() {
            // SAFETY: sole successful load above, with no exported pointer retained on error.
            unsafe { FreeLibrary(module) };
        }
        // On success the process holds the module for the lifetime of the resolved pointers.
        lib
    }

    fn checked(self) -> Result<Self, Error> {
        // SAFETY: the pinned ABI returns a library-owned C string.
        let version = unsafe { (self.version)() };
        if version.is_null() || unsafe { std::ffi::CStr::from_ptr(version) }.to_bytes() != b"1.0.20"
        {
            return Err(Error::Dependency);
        }
        self.initialize()?;
        Ok(self)
    }

    fn initialize(&self) -> Result<(), Error> {
        let entropy = Secret::random()?;
        INIT_ENTROPY.with(|slot| slot.set(Some(entropy)));
        // SAFETY: called once before Sodium initialization with a static C ABI
        // implementation. Both callbacks and the thread-local seed outlive these calls.
        let initialized = unsafe { (self.set_rng)(&INIT_RNG) == 0 && (self.init)() == 0 };
        let unconsumed = INIT_ENTROPY.with(Cell::take);
        if !initialized || unconsumed.is_some() {
            return Err(Error::Dependency);
        }
        Ok(())
    }
}

fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: each byte is live, writable, and exclusively borrowed.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

#[cfg(feature = "storage")]
pub fn erase_bytes(bytes: &mut [u8]) {
    wipe(bytes);
}

struct Secret<const N: usize>(Box<[u8; N]>);
impl<const N: usize> Secret<N> {
    fn zeroed() -> Self {
        Self(Box::new([0; N]))
    }
    fn random() -> Result<Self, Error> {
        let mut secret = Self::zeroed();
        fill_random(secret.0.as_mut())?;
        Ok(secret)
    }
}
impl<const N: usize> Drop for Secret<N> {
    fn drop(&mut self) {
        wipe(self.0.as_mut());
    }
}

pub struct KemSecret(Secret<ENC_SECRET>);
pub struct SigningSecret(Secret<SIG_SECRET>);
pub struct SharedSecret(Secret<SHARED_SECRET>);
pub struct Prk(Secret<32>);
pub struct AeadKey(Secret<32>);
pub struct Plaintext(Box<[u8]>);

#[cfg(feature = "storage")]
pub struct SecretBytes(Box<[u8]>);

#[cfg(feature = "storage")]
impl SecretBytes {
    pub fn zeroed(len: usize) -> Self {
        Self(vec![0; len].into_boxed_slice())
    }

    pub fn random(len: usize) -> Result<Self, Error> {
        let mut bytes = Self::zeroed(len);
        fill_random(&mut bytes.0)?;
        Ok(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn as_mut_bytes(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

#[cfg(feature = "storage")]
impl Drop for SecretBytes {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

#[cfg(feature = "storage")]
macro_rules! stored_secret {
    ($name:ty, $n:expr) => {
        impl $name {
            pub fn import(data: &[u8]) -> Result<Self, Error> {
                if data.len() != $n {
                    return Err(Error::Length);
                }
                let mut secret = Secret::zeroed();
                secret.0.copy_from_slice(data);
                Ok(Self(secret))
            }

            pub fn write_to(&self, target: &mut [u8]) -> Result<(), Error> {
                if target.len() != $n {
                    return Err(Error::Length);
                }
                target.copy_from_slice(self.0 .0.as_ref());
                Ok(())
            }
        }
    };
}
#[cfg(feature = "storage")]
stored_secret!(AeadKey, 32);
#[cfg(feature = "storage")]
stored_secret!(SigningSecret, SIG_SECRET);

impl Plaintext {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}
impl Drop for Plaintext {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

#[cfg(test)]
thread_local! {
    static FAIL_RANDOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn fill_random(bytes: &mut [u8]) -> Result<(), Error> {
    #[cfg(test)]
    if FAIL_RANDOM.with(|fault| fault.replace(false)) {
        return Err(Error::Random);
    }
    let status = system_random(bytes)?;
    if status != 0 {
        wipe(bytes);
        return Err(Error::Random);
    }
    Ok(())
}

#[cfg(windows)]
fn system_random(bytes: &mut [u8]) -> Result<i32, Error> {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    let len = u32::try_from(bytes.len()).map_err(|_| Error::Length)?;
    // SAFETY: buffer is writable for len bytes and the system RNG flag requires a null handle.
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    Ok(status)
}

#[cfg(target_os = "macos")]
fn system_random(bytes: &mut [u8]) -> Result<i32, Error> {
    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecRandomCopyBytes(rng: *const c_void, count: usize, bytes: *mut u8) -> i32;
    }
    // SAFETY: null selects kSecRandomDefault and the full slice is writable.
    Ok(unsafe { SecRandomCopyBytes(null(), bytes.len(), bytes.as_mut_ptr()) })
}

pub fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    fill_random(&mut bytes)?;
    Ok(bytes)
}

fn operation(code: c_int) -> Result<(), Error> {
    if code == 0 {
        Ok(())
    } else {
        Err(Error::Operation)
    }
}

fn bounded(data: &[u8]) -> Result<(), Error> {
    if data.len() <= MAX_FFI_BYTES {
        Ok(())
    } else {
        Err(Error::Length)
    }
}

pub fn kem_keypair() -> Result<([u8; ENC_PUBLIC], KemSecret), Error> {
    let mut pk = [0; ENC_PUBLIC];
    let mut sk = Secret::zeroed();
    let mut coins = Secret::<64>::random()?;
    // SAFETY: locked mode 3 uses 2 * SEED_BYTES (32) and the sizes in lib.rs.
    operation(unsafe {
        pqmagic_aigis_enc_3_std_keypair_internal(
            pk.as_mut_ptr(),
            sk.0.as_mut_ptr(),
            coins.0.as_mut_ptr(),
        )
    })?;
    Ok((pk, KemSecret(sk)))
}

pub fn encapsulate(pk: &[u8]) -> Result<([u8; ENC_CIPHERTEXT], SharedSecret), Error> {
    if pk.len() != ENC_PUBLIC {
        return Err(Error::Length);
    }
    let mut ct = [0; ENC_CIPHERTEXT];
    let mut ss = Secret::zeroed();
    let mut coins = Secret::<32>::random()?;
    // SAFETY: locked mode 3 reads exactly ENC_PUBLIC and SEED_BYTES (32), with disjoint fixed outputs.
    operation(unsafe {
        pqmagic_aigis_enc_3_std_enc_internal(
            ct.as_mut_ptr(),
            ss.0.as_mut_ptr(),
            pk.as_ptr(),
            coins.0.as_mut_ptr(),
        )
    })?;
    Ok((ct, SharedSecret(ss)))
}

pub fn decapsulate(sk: KemSecret, ct: &[u8]) -> Result<SharedSecret, Error> {
    if ct.len() != ENC_CIPHERTEXT {
        return Err(Error::Length);
    }
    let mut ss = Secret::zeroed();
    // SAFETY: exact sizes, live key and distinct initialized output.
    operation(unsafe {
        pqmagic_aigis_enc_3_std_dec(ss.0.as_mut_ptr(), ct.as_ptr(), sk.0 .0.as_ptr())
    })?;
    Ok(SharedSecret(ss))
}

pub fn signing_keypair() -> Result<([u8; SIG_PUBLIC], SigningSecret), Error> {
    let mut pk = [0; SIG_PUBLIC];
    let mut sk = Secret::zeroed();
    let mut coins = Secret::<32>::random()?;
    // SAFETY: locked mode 2 takes SEEDBYTES (32) and writes the declared public and private lengths.
    operation(unsafe {
        pqmagic_aigis_sig2_std_keypair_internal(
            pk.as_mut_ptr(),
            sk.0.as_mut_ptr(),
            coins.0.as_mut_ptr(),
        )
    })?;
    Ok((pk, SigningSecret(sk)))
}

pub fn sign(sk: &SigningSecret, message: &[u8]) -> Result<[u8; SIGNATURE], Error> {
    bounded(message)?;
    let mut signature = [0; SIGNATURE];
    let mut len = 0;
    // SAFETY: inputs are live, context is empty, and mode 2's output capacity is SIGNATURE.
    operation(unsafe {
        pqmagic_aigis_sig2_std_signature(
            signature.as_mut_ptr(),
            &mut len,
            message.as_ptr(),
            message.len(),
            null(),
            0,
            sk.0 .0.as_ptr(),
        )
    })?;
    if len != SIGNATURE {
        return Err(Error::Length);
    }
    Ok(signature)
}

pub fn verify(pk: &[u8], message: &[u8], signature: &[u8]) -> Result<(), Error> {
    bounded(message)?;
    if pk.len() != SIG_PUBLIC || signature.len() != SIGNATURE {
        return Err(Error::Length);
    }
    // SAFETY: checked buffer sizes and a null pointer for the zero-length context.
    let code = unsafe {
        pqmagic_aigis_sig2_std_verify(
            signature.as_ptr(),
            signature.len(),
            message.as_ptr(),
            message.len(),
            null(),
            0,
            pk.as_ptr(),
        )
    };
    if code == 0 {
        Ok(())
    } else {
        Err(Error::Verification)
    }
}

#[derive(Clone, Copy)]
pub struct Crypto(&'static Sodium);

impl Crypto {
    pub fn new() -> Result<Self, Error> {
        static SODIUM: OnceLock<Sodium> = OnceLock::new();
        static INIT: Mutex<()> = Mutex::new(());
        if let Some(sodium) = SODIUM.get() {
            return Ok(Self(sodium));
        }
        let _guard = INIT.lock().map_err(|_| Error::Dependency)?;
        if let Some(sodium) = SODIUM.get() {
            return Ok(Self(sodium));
        }
        SODIUM.set(Sodium::load()?).map_err(|_| Error::Dependency)?;
        SODIUM.get().map(Self).ok_or(Error::Dependency)
    }

    pub fn sha256(self, input: &[u8]) -> Result<[u8; 32], Error> {
        bounded(input)?;
        let mut hash = [0; 32];
        // SAFETY: SHA-256 writes 32 bytes to hash and reads exactly input.len() bytes.
        operation(unsafe {
            (self.0.sha256)(hash.as_mut_ptr(), input.as_ptr(), input.len() as u64)
        })?;
        Ok(hash)
    }

    pub fn extract(self, salt: &[u8; 32], secret: &SharedSecret) -> Result<Prk, Error> {
        self.extract_ikm(salt, secret.0 .0.as_ref())
    }

    fn extract_ikm(self, salt: &[u8; 32], ikm: &[u8]) -> Result<Prk, Error> {
        let mut prk = Secret::zeroed();
        // SAFETY: 32-byte output, disjoint and live salt and IKM.
        operation(unsafe {
            (self.0.extract)(
                prk.0.as_mut_ptr(),
                salt.as_ptr(),
                salt.len(),
                ikm.as_ptr(),
                ikm.len(),
            )
        })?;
        Ok(Prk(prk))
    }

    #[cfg(feature = "storage")]
    pub fn local_keys(self, master: &SecretBytes) -> Result<LocalKeys, Error> {
        if master.as_bytes().len() != 32 {
            return Err(Error::Length);
        }
        let salt = self.sha256(b"AigisType/local/1")?;
        let prk = self.extract_ikm(&salt, master.as_bytes())?;
        Ok(LocalKeys {
            crypto: self,
            record: self.expand(&prk, b"AigisType/local/1/record")?,
            index: self.expand(&prk, b"AigisType/local/1/index")?,
        })
    }

    pub fn expand(self, prk: &Prk, info: &[u8]) -> Result<AeadKey, Error> {
        bounded(info)?;
        let mut key = Secret::zeroed();
        // SAFETY: output and PRK are disjoint fixed 32-byte buffers, info is length-delimited.
        operation(unsafe {
            (self.0.expand)(
                key.0.as_mut_ptr(),
                32,
                info.as_ptr().cast(),
                info.len(),
                prk.0 .0.as_ptr(),
            )
        })?;
        Ok(AeadKey(key))
    }

    pub fn seal(
        self,
        key: &AeadKey,
        nonce: &[u8; NONCE_BYTES],
        body: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, Error> {
        bounded(body)?;
        bounded(aad)?;
        let mut ciphertext = vec![0; body.len() + TAG_BYTES];
        let mut written = 0;
        // SAFETY: combined output has room for body plus tag, key and nonce sizes are fixed.
        operation(unsafe {
            (self.0.seal)(
                ciphertext.as_mut_ptr(),
                &mut written,
                body.as_ptr(),
                body.len() as u64,
                aad.as_ptr(),
                aad.len() as u64,
                null(),
                nonce.as_ptr(),
                key.0 .0.as_ptr(),
            )
        })?;
        if written as usize != ciphertext.len() {
            return Err(Error::Length);
        }
        Ok(ciphertext)
    }

    pub fn open(
        self,
        key: &AeadKey,
        nonce: &[u8; NONCE_BYTES],
        ciphertext: &[u8],
        aad: &[u8],
    ) -> Result<Plaintext, Error> {
        bounded(ciphertext)?;
        bounded(aad)?;
        let len = ciphertext
            .len()
            .checked_sub(TAG_BYTES)
            .ok_or(Error::Length)?;
        let mut plain = Plaintext(vec![0; len].into_boxed_slice());
        let mut written = 0;
        // SAFETY: output has the exact maximum plaintext size and is wiped on all error paths.
        let code = unsafe {
            (self.0.open)(
                plain.0.as_mut_ptr(),
                &mut written,
                null_mut(),
                ciphertext.as_ptr(),
                ciphertext.len() as u64,
                aad.as_ptr(),
                aad.len() as u64,
                nonce.as_ptr(),
                key.0 .0.as_ptr(),
            )
        };
        if code != 0 {
            return Err(Error::Verification);
        }
        if written as usize != len {
            return Err(Error::Length);
        }
        Ok(plain)
    }
}

#[cfg(feature = "storage")]
pub struct LocalKeys {
    crypto: Crypto,
    record: AeadKey,
    index: AeadKey,
}

#[cfg(feature = "storage")]
impl LocalKeys {
    pub fn index(&self, message: &[u8]) -> Result<[u8; 32], Error> {
        bounded(message)?;
        let mut mac = [0; 32];
        // SAFETY: HMAC-SHA256 reads exactly message.len() and a 32-byte key.
        operation(unsafe {
            (self.crypto.0.hmac)(
                mac.as_mut_ptr(),
                message.as_ptr(),
                message.len() as u64,
                self.index.0 .0.as_ptr(),
            )
        })?;
        Ok(mac)
    }

    pub fn seal(
        &self,
        nonce: &[u8; NONCE_BYTES],
        body: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, Error> {
        self.crypto.seal(&self.record, nonce, body, aad)
    }

    pub fn open(
        &self,
        nonce: &[u8; NONCE_BYTES],
        body: &[u8],
        aad: &[u8],
    ) -> Result<Plaintext, Error> {
        self.crypto.open(&self.record, nonce, body, aad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vector<const N: usize>(name: &str) -> [u8; N] {
        let value = include_str!("../../../AigisType-Codex-Spec-v0.2.md")
            .lines()
            .filter_map(|line| line.split_once(" = "))
            .find_map(|(key, value)| {
                (key.trim_end() == name
                    && value.len() == 2 * N
                    && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .then_some(value)
            })
            .unwrap();
        std::array::from_fn(|i| u8::from_str_radix(&value[2 * i..2 * i + 2], 16).unwrap())
    }

    #[test]
    fn at2_known_hkdf_prk_and_four_keys() {
        let crypto = Crypto::new().unwrap();
        let transcript = vector::<32>("T");
        let alice_id = vector::<32>("ID_A");
        let bob_id = vector::<32>("ID_B");
        let mut input = Secret::zeroed();
        for (i, byte) in input.0.iter_mut().enumerate() {
            *byte = i as u8;
        }
        let prk = crypto.extract(&transcript, &SharedSecret(input)).unwrap();
        assert!(prk.0 .0.as_ref() == &vector::<32>("PRK"));
        for label in ["dm/A>B", "dm/B>A", "wrap/A>B", "wrap/B>A"] {
            let domain = format!("AigisType/2/{label}");
            let mut info = Vec::new();
            for part in [domain.as_bytes(), &transcript, &alice_id, &bob_id] {
                info.extend((part.len() as u32).to_be_bytes());
                info.extend(part);
            }
            let key = crypto.expand(&prk, &info).unwrap();
            assert!(key.0 .0.as_ref() == &vector::<32>(label));
        }
        eprintln!("CR-02 Rust wrappers match the AT2 §11 PRK and four direction keys");
    }

    #[test]
    fn random_errors_are_fallible() {
        for probe in [
            || random::<24>().map(|_| ()),
            || kem_keypair().map(|_| ()),
            || signing_keypair().map(|_| ()),
            || encapsulate(&[0; ENC_PUBLIC]).map(|_| ()),
        ] {
            FAIL_RANDOM.with(|fault| fault.set(true));
            assert_eq!(probe(), Err(Error::Random));
        }
        assert!(random::<24>().is_ok());
        FAIL_RANDOM.with(|fault| fault.set(true));
        assert_eq!(Sodium::load().err(), Some(Error::Random));
        assert!(Crypto::new().is_ok());
        eprintln!("CR-03 fallible system RNG paths");
    }

    #[test]
    fn fixed_abi_and_empty_external_context() {
        let (pk, sk) = signing_keypair().unwrap();
        let message = b"AT2 domain";
        let signature = sign(&sk, message).unwrap();
        assert_eq!(verify(&pk, message, &signature), Ok(()));
        assert_eq!(
            verify(&pk[..SIG_PUBLIC - 1], message, &signature),
            Err(Error::Length)
        );
        assert_eq!(
            verify(&pk, message, &signature[..SIGNATURE - 1]),
            Err(Error::Length)
        );
        assert_eq!(
            verify(&pk, b"another domain", &signature),
            Err(Error::Verification)
        );
        assert_eq!(encapsulate(&[0; ENC_PUBLIC - 1]).err(), Some(Error::Length));
        let (_, kem_sk) = kem_keypair().unwrap();
        assert_eq!(
            decapsulate(kem_sk, &[0; ENC_CIPHERTEXT - 1]).err(),
            Some(Error::Length)
        );
        let mut nonempty_context_signature = [0; SIGNATURE];
        let mut len = 0;
        let context = [1u8];
        // SAFETY: all buffers are live and sized as the pinned C header specifies.
        assert_eq!(
            unsafe {
                pqmagic_aigis_sig2_std_signature(
                    nonempty_context_signature.as_mut_ptr(),
                    &mut len,
                    message.as_ptr(),
                    message.len(),
                    context.as_ptr(),
                    context.len(),
                    sk.0 .0.as_ptr(),
                )
            },
            0
        );
        assert_eq!(len, SIGNATURE);
        assert_eq!(
            verify(&pk, message, &nonempty_context_signature),
            Err(Error::Verification)
        );
        eprintln!("CR-03 fixed ABI lengths and empty external signature context");
    }
}
