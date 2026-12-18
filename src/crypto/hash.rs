// hactool's sha.h. Only SHA-256 is implemented: no hactool code asks for SHA-1.

use std::ffi::{c_int, c_void};
use std::slice;

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use super::fatal;

const DIGEST: usize = 32;

unsafe extern "C" {
    /// `HASH_TYPE_SHA256`, from compat/crypto.c so it can't drift from sha.h.
    static hactool_hash_type_sha256: c_int;
}

pub struct ShaCtx(Sha256);

/// # Safety
/// `data` must be valid for `len` bytes.
unsafe fn bytes<'a>(data: *const c_void, len: usize) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    unsafe { slice::from_raw_parts(data.cast::<u8>(), len) }
}

/// # Safety
/// Always safe to call; `unsafe` only for the C ABI.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn new_sha_ctx(hash_type: c_int, _hmac: c_int) -> *mut ShaCtx {
    // The `hmac` flag only reserved HMAC state in Mbed TLS; these contexts always hash plainly.
    if hash_type != unsafe { hactool_hash_type_sha256 } {
        fatal("Failed to set up hash context!");
    }
    Box::into_raw(Box::new(ShaCtx(Sha256::new())))
}

/// # Safety
/// `ctx` must be null or come from `new_sha_ctx`, and not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn free_sha_ctx(ctx: *mut ShaCtx) {
    if !ctx.is_null() {
        drop(unsafe { Box::from_raw(ctx) });
    }
}

/// # Safety
/// `ctx` must come from `new_sha_ctx`, and `data` be valid for `l` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sha_update(ctx: *mut ShaCtx, data: *const c_void, l: usize) {
    unsafe { &mut *ctx }.0.update(unsafe { bytes(data, l) });
}

/// # Safety
/// `ctx` must come from `new_sha_ctx`, and `hash` be valid for 32 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sha_get_hash(ctx: *mut ShaCtx, hash: *mut u8) {
    let digest = unsafe { &mut *ctx }.0.finalize_reset();
    unsafe { std::ptr::copy_nonoverlapping(digest.as_ptr(), hash, DIGEST) };
}

/// # Safety
/// `digest` must be valid for 32 bytes and `data` for `l` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sha256_hash_buffer(digest: *mut u8, data: *const c_void, l: usize) {
    let hash = Sha256::digest(unsafe { bytes(data, l) });
    unsafe { std::ptr::copy_nonoverlapping(hash.as_ptr(), digest, DIGEST) };
}

/// # Safety
/// `digest` must be valid for 32 bytes, `secret` for `s_l` bytes and `data` for `d_l` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sha256_get_buffer_hmac(
    digest: *mut c_void,
    secret: *const c_void,
    s_l: usize,
    data: *const c_void,
    d_l: usize,
) {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(unsafe { bytes(secret, s_l) })
        .unwrap_or_else(|_| fatal("Failed to set up HMAC secret context!"));
    mac.update(unsafe { bytes(data, d_l) });
    let tag = mac.finalize().into_bytes();
    unsafe { std::ptr::copy_nonoverlapping(tag.as_ptr(), digest.cast::<u8>(), DIGEST) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn hash(data: &[u8]) -> Vec<u8> {
        let mut out = [0u8; DIGEST];
        unsafe { sha256_hash_buffer(out.as_mut_ptr(), data.as_ptr().cast(), data.len()) };
        out.to_vec()
    }

    fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
        let mut out = [0u8; DIGEST];
        unsafe {
            sha256_get_buffer_hmac(
                out.as_mut_ptr().cast(),
                key.as_ptr().cast(),
                key.len(),
                data.as_ptr().cast(),
                data.len(),
            )
        };
        out.to_vec()
    }

    #[test]
    fn matches_published_vectors() {
        // FIPS 180-2, appendix B.1.
        let abc = hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hash(b"abc"), abc);
        // RFC 4231, test cases 2 and 6 (a key longer than the block).
        assert_eq!(
            hmac(b"Jefe", b"what do ya want for nothing?"),
            hex("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843")
        );
        assert_eq!(
            hmac(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            ),
            hex("60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54")
        );
    }

    #[test]
    fn a_context_hashes_its_updates_in_order() {
        let data: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
        let mut out = [0u8; DIGEST];
        unsafe {
            let ctx = new_sha_ctx(hactool_hash_type_sha256, 0);
            for part in data.chunks(77) {
                sha_update(ctx, part.as_ptr().cast(), part.len());
            }
            sha_update(ctx, std::ptr::null(), 0);
            sha_get_hash(ctx, out.as_mut_ptr());
            free_sha_ctx(ctx);
        }
        assert_eq!(out.to_vec(), hash(&data));
    }
}
