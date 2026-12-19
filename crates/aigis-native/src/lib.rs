//! ABI sizes from PQMagic 6e92df46, checked by tests/native.c before Rust integration.
pub const ENC_PUBLIC: usize = 992;
pub const ENC_SECRET: usize = 2304;
pub const ENC_CIPHERTEXT: usize = 1056;
pub const SHARED_SECRET: usize = 32;
pub const SIG_PUBLIC: usize = 1312;
pub const SIG_SECRET: usize = 3376;
pub const SIGNATURE: usize = 2445;

#[cfg(feature = "native")]
mod backend;
#[cfg(feature = "native")]
pub use backend::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at1_control_frame_lengths() {
        let common = 5 + 16 + 3 * 4 + SIG_PUBLIC + SIGNATURE;
        assert_eq!(common + ENC_PUBLIC, 4782);
        assert_eq!(common + 32 + 16 + ENC_CIPHERTEXT, 4894);
    }
}
