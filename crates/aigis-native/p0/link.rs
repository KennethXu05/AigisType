//! P0 static-link smoke tests only. Synthetic identities, no exported API.
use std::ffi::c_int;

#[link(name = "pqmagic_std", kind = "static")]
#[link(name = "advapi32")]
unsafe extern "C" {
    fn pqmagic_aigis_enc_3_std_keypair(pk: *mut u8, sk: *mut u8) -> c_int;
    fn pqmagic_aigis_enc_3_std_enc(ct: *mut u8, ss: *mut u8, pk: *const u8) -> c_int;
    fn pqmagic_aigis_enc_3_std_dec(ss: *mut u8, ct: *const u8, sk: *const u8) -> c_int;
    fn pqmagic_aigis_sig2_std_keypair(pk: *mut u8, sk: *mut u8) -> c_int;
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

#[test]
fn enc_iii_round_trip() {
    let (mut pk, mut sk, mut ct) = ([0; 992], [0; 2304], [0; 1056]);
    let (mut a, mut b) = ([0; 32], [0; 32]);
    // SAFETY: fixed widths match the pinned C API, disjoint buffers live across each call.
    unsafe {
        assert_eq!(
            pqmagic_aigis_enc_3_std_keypair(pk.as_mut_ptr(), sk.as_mut_ptr()),
            0
        );
        assert_eq!(
            pqmagic_aigis_enc_3_std_enc(ct.as_mut_ptr(), b.as_mut_ptr(), pk.as_ptr()),
            0
        );
        assert_eq!(
            pqmagic_aigis_enc_3_std_dec(a.as_mut_ptr(), ct.as_ptr(), sk.as_ptr()),
            0
        );
    }
    assert!(a == b);
}

#[test]
fn sig_ii_detached() {
    let (mut pk, mut sk, mut sig) = ([0; 1312], [0; 3376], [0; 2445]);
    let (mut len, mut msg, ctx) = (0usize, *b"AT1 test", [0u8]);
    // SAFETY: same pinned ABI. The external context has length zero with a valid pointer.
    unsafe {
        assert_eq!(
            pqmagic_aigis_sig2_std_keypair(pk.as_mut_ptr(), sk.as_mut_ptr()),
            0
        );
        assert_eq!(
            pqmagic_aigis_sig2_std_signature(
                sig.as_mut_ptr(),
                &mut len,
                msg.as_ptr(),
                msg.len(),
                ctx.as_ptr(),
                0,
                sk.as_ptr()
            ),
            0
        );
        assert_eq!(len, sig.len());
        let verify = |m: &[u8]| {
            pqmagic_aigis_sig2_std_verify(
                sig.as_ptr(),
                len,
                m.as_ptr(),
                m.len(),
                ctx.as_ptr(),
                0,
                pk.as_ptr(),
            )
        };
        assert_eq!(verify(&msg), 0);
        msg[0] ^= 1;
        assert_ne!(verify(&msg), 0);
    }
}
