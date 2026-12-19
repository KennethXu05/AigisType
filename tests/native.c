/* AT1 dependency checks only. No production secrets or protocol state. */
#include <stdio.h>
#include <string.h>
#include <pqmagic_api.h>
#include <sodium.h>

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "FAIL line %d: %s\n", __LINE__, #x); return 1; } } while (0)
typedef unsigned char byte;
_Static_assert(sizeof(void *) == 8, "Windows x64 required");
_Static_assert(AIGIS_ENC_3_PUBLICKEYBYTES == 992 && AIGIS_ENC_3_SECRETKEYBYTES == 2304 &&
               AIGIS_ENC_3_CIPHERTEXTBYTES == 1056 && AIGIS_ENC_3_SSBYTES == 32, "KEM ABI");
_Static_assert(AIGIS_SIG2_PUBLICKEYBYTES == 1312 && AIGIS_SIG2_SECRETKEYBYTES == 3376 &&
               AIGIS_SIG2_SIGBYTES == 2445, "signature ABI");

static int kem(void) {
    byte pk[AIGIS_ENC_3_PUBLICKEYBYTES], sk[AIGIS_ENC_3_SECRETKEYBYTES];
    byte ct[AIGIS_ENC_3_CIPHERTEXTBYTES], alice[32], bob[32];
    CHECK(pqmagic_aigis_enc_3_std_keypair(pk, sk) == 0);
    CHECK(pqmagic_aigis_enc_3_std_enc(ct, bob, pk) == 0);
    CHECK(pqmagic_aigis_enc_3_std_dec(alice, ct, sk) == 0);
    CHECK(sodium_memcmp(alice, bob, sizeof alice) == 0);
    ct[0] ^= 1;
    int rc = pqmagic_aigis_enc_3_std_dec(alice, ct, sk);
    CHECK(rc != 0 || sodium_memcmp(alice, bob, sizeof alice) != 0);
    sodium_memzero(sk, sizeof sk);
    sodium_memzero(alice, sizeof alice);
    sodium_memzero(bob, sizeof bob);
    return 0;
}

static int signature(void) {
    byte pk[AIGIS_SIG2_PUBLICKEYBYTES], sk[AIGIS_SIG2_SECRETKEYBYTES];
    byte other[sizeof pk], other_sk[sizeof sk], sig[AIGIS_SIG2_SIGBYTES];
    byte msg[] = "AT1 synthetic sample", empty[] = {0};
    size_t len = 0;
    CHECK(pqmagic_aigis_sig2_std_keypair(pk, sk) == 0);
    CHECK(pqmagic_aigis_sig2_std_keypair(other, other_sk) == 0);
    CHECK(pqmagic_aigis_sig2_std_signature(sig, &len, msg, sizeof msg-1, empty, 0, sk) == 0);
    CHECK(len == sizeof sig);
    CHECK(pqmagic_aigis_sig2_std_verify(sig, len, msg, sizeof msg-1, empty, 0, pk) == 0);
    CHECK(pqmagic_aigis_sig2_std_verify(sig, len, msg, sizeof msg-1, empty, 0, other) != 0);
    CHECK(pqmagic_aigis_sig2_std_verify(sig, len-1, msg, sizeof msg-1, empty, 0, pk) != 0);
    msg[0] ^= 1;
    CHECK(pqmagic_aigis_sig2_std_verify(sig, len, msg, sizeof msg-1, empty, 0, pk) != 0);
    msg[0] ^= 1;
    sig[len-1] ^= 1;
    CHECK(pqmagic_aigis_sig2_std_verify(sig, len, msg, sizeof msg-1, empty, 0, pk) != 0);
    sodium_memzero(sk, sizeof sk);
    sodium_memzero(other_sk, sizeof other_sk);
    return 0;
}

static int aead(void) {
    byte key[32], header[46] = {'A','T',1,1,0x10}, msg[30], cipher[46], plain[30];
    unsigned long long clen = 0, plen = 0;
    CHECK(crypto_aead_xchacha20poly1305_ietf_keybytes() == sizeof key);
    CHECK(crypto_aead_xchacha20poly1305_ietf_npubbytes() == 24);
    CHECK(crypto_aead_xchacha20poly1305_ietf_abytes() == 16);
    randombytes_buf(key, sizeof key);
    randombytes_buf(header+5, 16);
    randombytes_buf(header+22, 24);
    randombytes_buf(msg, sizeof msg);
    CHECK(crypto_aead_xchacha20poly1305_ietf_encrypt(cipher, &clen, msg, sizeof msg,
          header, sizeof header, NULL, header+22, key) == 0);
    CHECK(clen == sizeof cipher);
    for (int i = 0; i < 4; ++i) {
        byte *flip[] = {NULL, &header[5], &cipher[0], &cipher[45]};
        if (i) *flip[i] ^= 1;
        int rc = crypto_aead_xchacha20poly1305_ietf_decrypt(plain, &plen, NULL, cipher, clen,
                 header, sizeof header, header+22, key);
        if (!i) CHECK(rc == 0 && plen == sizeof msg && !memcmp(msg, plain, sizeof msg));
        else {
            CHECK(rc != 0 && plen == 0);
            *flip[i] ^= 1;
        }
    }
    sodium_memzero(key, sizeof key);
    return 0;
}

int main(void) {
    CHECK(sodium_init() >= 0);
    printf("libsodium %s\n", sodium_version_string());
    for (int i = 0; i < 32; ++i) {
        CHECK(kem() == 0);
        CHECK(signature() == 0);
        CHECK(aead() == 0);
    }
    puts("PASS x32 Enc-III pk=992 sk=2304 ct=1056 ss=32 shared secret match, damaged CT not accepted as original");
    puts("PASS x32 Sig-II pk=1312 sk=3376 signature=2445 detached ctx_len=0, wrong key, message, signature, length rejected");
    puts("PASS x32 XChaCha20-Poly1305-IETF key=32 nonce=24 tag=16, AAD, ciphertext, tag tampering rejected");
    return 0;
}
