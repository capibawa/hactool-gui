// hactool's AES interface (vendor/hactool/aes.h), backed by RustCrypto instead of the vendored
// Mbed TLS 2.6.1, whose hardware AES path only builds with GCC. These crates pick AES-NI or the
// ARMv8 AES instructions at runtime, which made AES-CTR about 30x faster under MSVC.
//
// Behavior matches the Mbed TLS wrapper it replaces, except that CBC decryption now writes the
// final block, and chains from it: Mbed TLS held it back for padding handling and hactool never
// flushed it.

use std::ffi::{c_int, c_uint, c_void};
use std::slice;

use aes::Aes128;
use aes::cipher::{
    Array, BlockCipherDecrypt, BlockCipherEncrypt, InnerIvInit, KeyInit, StreamCipher,
};
use cmac::{Cmac, Mac};
use xts_mode::Xts128;

const BLOCK: usize = 16;

unsafe extern "C" {
    // `aes_mode_t` values, from compat/aes.c so they can't drift from aes.h.
    static hactool_aes_mode_ecb: c_int;
    static hactool_aes_mode_ctr: c_int;
    static hactool_aes_mode_xts: c_int;
    static hactool_aes_mode_cbc: c_int;
    // C's, so hactool's stdio is flushed as with its own FATAL_ERROR.
    fn exit(status: c_int) -> !;
}

/// Reports like hactool's `FATAL_ERROR` and exits.
fn fatal(message: &str) -> ! {
    eprintln!("Error: {message}");
    unsafe { exit(1) }
}

enum Cipher {
    Ecb(Aes128),
    Ctr(Aes128),
    Cbc(Aes128),
    Xts(Box<Xts128<Aes128>>),
}

pub struct AesCtx {
    cipher: Cipher,
    /// CTR counter, CBC chaining value or XTS tweak, by `Direction`. The Mbed TLS wrapper kept
    /// separate encrypt and decrypt contexts, so one direction never advances the other's.
    iv: [[u8; BLOCK]; 2],
}

#[derive(Clone, Copy)]
enum Direction {
    Encrypt = 0,
    Decrypt = 1,
}

impl AesCtx {
    fn new(key: &[u8], mode: c_int) -> Self {
        let (ecb, ctr, xts, cbc) = unsafe {
            (
                hactool_aes_mode_ecb,
                hactool_aes_mode_ctr,
                hactool_aes_mode_xts,
                hactool_aes_mode_cbc,
            )
        };
        let aes = |key: &[u8]| {
            Aes128::new_from_slice(key)
                .unwrap_or_else(|_| fatal("Failed to set key for AES context!"))
        };
        let cipher = match mode {
            m if m == xts => {
                if key.len() != 2 * BLOCK {
                    fatal("Failed to set key for AES context!");
                }
                // First half encrypts the data, second half the tweak.
                Cipher::Xts(Box::new(Xts128::new(
                    aes(&key[..BLOCK]),
                    aes(&key[BLOCK..]),
                )))
            }
            m if m == ecb => Cipher::Ecb(aes(key)),
            m if m == ctr => Cipher::Ctr(aes(key)),
            m if m == cbc => Cipher::Cbc(aes(key)),
            _ => fatal("Failed to set up AES context!"),
        };
        Self {
            cipher,
            iv: [[0; BLOCK]; 2],
        }
    }

    fn set_iv(&mut self, iv: &[u8]) {
        if matches!(self.cipher, Cipher::Ecb(_)) {
            return;
        }
        let Some(iv) = iv.get(..BLOCK) else {
            fatal("Failed to set IV for AES context!");
        };
        for state in &mut self.iv {
            state.copy_from_slice(iv);
        }
    }

    /// Transforms `data` in place. Trailing bytes short of a block are left as they are, except
    /// in CTR, which handles any length, and XTS, which steals ciphertext.
    fn apply(&mut self, data: &mut [u8], direction: Direction) {
        let iv = &mut self.iv[direction as usize];
        match &self.cipher {
            Cipher::Ctr(aes) => {
                let start = Array::from(*iv);
                let core = ctr::CtrCore::<Aes128, ctr::flavors::Ctr128BE>::inner_iv_init(
                    aes.clone(),
                    &start,
                );
                ctr::Ctr128BE::from_core(core).apply_keystream(data);
                // Each call starts on a fresh block, as with Mbed TLS.
                let used = data.len().div_ceil(BLOCK) as u128;
                *iv = u128::from_be_bytes(*iv).wrapping_add(used).to_be_bytes();
            }
            Cipher::Ecb(aes) => {
                for block in data.as_chunks_mut::<BLOCK>().0 {
                    let block = Array::slice_as_mut_array(block).unwrap();
                    match direction {
                        Direction::Encrypt => aes.encrypt_block(block),
                        Direction::Decrypt => aes.decrypt_block(block),
                    }
                }
            }
            Cipher::Cbc(aes) => {
                for block in data.as_chunks_mut::<BLOCK>().0 {
                    match direction {
                        Direction::Encrypt => {
                            xor(block, iv);
                            aes.encrypt_block(Array::slice_as_mut_array(&mut block[..]).unwrap());
                            *iv = *block;
                        }
                        Direction::Decrypt => {
                            let ciphertext = *block;
                            aes.decrypt_block(Array::slice_as_mut_array(&mut block[..]).unwrap());
                            xor(block, iv);
                            *iv = ciphertext;
                        }
                    }
                }
            }
            Cipher::Xts(xts) => {
                // Mbed TLS rejects (and so skips) a unit shorter than one block.
                if data.len() < BLOCK {
                    return;
                }
                match direction {
                    Direction::Encrypt => xts.encrypt_sector(data, Array::from(*iv)),
                    Direction::Decrypt => xts.decrypt_sector(data, Array::from(*iv)),
                }
            }
        }
    }
}

fn xor(block: &mut [u8; BLOCK], with: &[u8; BLOCK]) {
    for (b, w) in block.iter_mut().zip(with) {
        *b ^= w;
    }
}

/// Runs `f` over `dst`, after copying `src` into it unless they're the same buffer.
///
/// # Safety
/// `src` and `dst` must each be valid for `len` bytes.
unsafe fn in_place(dst: *mut c_void, src: *const c_void, len: usize, f: impl FnOnce(&mut [u8])) {
    if len == 0 {
        return;
    }
    let dst = dst.cast::<u8>();
    if dst.cast_const() != src.cast::<u8>() {
        // Copy, not a borrowed source slice, since callers may pass overlapping buffers.
        unsafe { std::ptr::copy(src.cast::<u8>(), dst, len) };
    }
    f(unsafe { slice::from_raw_parts_mut(dst, len) });
}

/// # Safety
/// `key` must be valid for `key_size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn new_aes_ctx(
    key: *const c_void,
    key_size: c_uint,
    mode: c_int,
) -> *mut AesCtx {
    let key = unsafe { slice::from_raw_parts(key.cast::<u8>(), key_size as usize) };
    Box::into_raw(Box::new(AesCtx::new(key, mode)))
}

/// # Safety
/// `ctx` must be null or come from `new_aes_ctx`, and not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn free_aes_ctx(ctx: *mut AesCtx) {
    if !ctx.is_null() {
        drop(unsafe { Box::from_raw(ctx) });
    }
}

/// # Safety
/// `ctx` must come from `new_aes_ctx`, and `iv` be valid for `l` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aes_setiv(ctx: *mut AesCtx, iv: *const c_void, l: usize) {
    let iv = unsafe { slice::from_raw_parts(iv.cast::<u8>(), l) };
    unsafe { &mut *ctx }.set_iv(iv);
}

/// # Safety
/// `ctx` must come from `new_aes_ctx`, and `dst` and `src` be valid for `l` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aes_encrypt(
    ctx: *mut AesCtx,
    dst: *mut c_void,
    src: *const c_void,
    l: usize,
) {
    let ctx = unsafe { &mut *ctx };
    unsafe { in_place(dst, src, l, |data| ctx.apply(data, Direction::Encrypt)) };
}

/// # Safety
/// `ctx` must come from `new_aes_ctx`, and `dst` and `src` be valid for `l` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aes_decrypt(
    ctx: *mut AesCtx,
    dst: *mut c_void,
    src: *const c_void,
    l: usize,
) {
    let ctx = unsafe { &mut *ctx };
    unsafe { in_place(dst, src, l, |data| ctx.apply(data, Direction::Decrypt)) };
}

/// # Safety
/// `dst` must be valid for 16 bytes, `src` for `size` bytes and `key` for 16 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aes_calculate_cmac(
    dst: *mut c_void,
    src: *const c_void,
    size: usize,
    key: *const c_void,
) {
    let key = unsafe { slice::from_raw_parts(key.cast::<u8>(), BLOCK) };
    let src = unsafe { slice::from_raw_parts(src.cast::<u8>(), size) };
    let mut mac = <Cmac<Aes128> as KeyInit>::new_from_slice(key)
        .unwrap_or_else(|_| fatal("Failed to calculate CMAC!"));
    mac.update(src);
    let tag = mac.finalize().into_bytes();
    unsafe { std::ptr::copy_nonoverlapping(tag.as_ptr(), dst.cast::<u8>(), BLOCK) };
}

/// hactool's sector tweak: the sector number, big-endian.
fn sector_tweak(sector: usize) -> [u8; BLOCK] {
    (sector as u128).to_be_bytes()
}

/// # Safety
/// `ctx` must come from `new_aes_ctx`, and `dst` and `src` be valid for `l` bytes.
unsafe fn xts(
    ctx: *mut AesCtx,
    dst: *mut c_void,
    src: *const c_void,
    l: usize,
    sector: usize,
    sector_size: usize,
    direction: Direction,
) {
    if sector_size == 0 || !l.is_multiple_of(sector_size) {
        fatal("Length must be multiple of sectors!");
    }
    let ctx = unsafe { &mut *ctx };
    unsafe {
        in_place(dst, src, l, |data| {
            for (i, unit) in data.chunks_exact_mut(sector_size).enumerate() {
                ctx.set_iv(&sector_tweak(sector + i));
                ctx.apply(unit, direction);
            }
        })
    };
}

/// # Safety
/// As for `aes_encrypt`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aes_xts_encrypt(
    ctx: *mut AesCtx,
    dst: *mut c_void,
    src: *const c_void,
    l: usize,
    sector: usize,
    sector_size: usize,
) {
    unsafe { xts(ctx, dst, src, l, sector, sector_size, Direction::Encrypt) };
}

/// # Safety
/// As for `aes_encrypt`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aes_xts_decrypt(
    ctx: *mut AesCtx,
    dst: *mut c_void,
    src: *const c_void,
    l: usize,
    sector: usize,
    sector_size: usize,
) {
    unsafe { xts(ctx, dst, src, l, sector, sector_size, Direction::Decrypt) };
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

    /// Runs `op` on a fresh context through the C entry points, out of place and in place,
    /// and checks both agree.
    fn run(
        key: &[u8],
        mode: c_int,
        iv: Option<&[u8]>,
        data: &[u8],
        op: impl Fn(*mut AesCtx, *mut c_void, *const c_void, usize),
    ) -> Vec<u8> {
        let results: Vec<Vec<u8>> = [false, true]
            .into_iter()
            .map(|in_place| unsafe {
                let ctx = new_aes_ctx(key.as_ptr().cast(), key.len() as c_uint, mode);
                if let Some(iv) = iv {
                    aes_setiv(ctx, iv.as_ptr().cast(), iv.len());
                }
                let mut out = if in_place {
                    data.to_vec()
                } else {
                    vec![0; data.len()]
                };
                let src = if in_place {
                    out.as_ptr()
                } else {
                    data.as_ptr()
                };
                op(ctx, out.as_mut_ptr().cast(), src.cast(), data.len());
                free_aes_ctx(ctx);
                out
            })
            .collect();
        assert_eq!(results[0], results[1], "in-place result differs");
        results.into_iter().next().unwrap()
    }

    fn enc(ctx: *mut AesCtx, dst: *mut c_void, src: *const c_void, l: usize) {
        unsafe { aes_encrypt(ctx, dst, src, l) }
    }

    fn dec(ctx: *mut AesCtx, dst: *mut c_void, src: *const c_void, l: usize) {
        unsafe { aes_decrypt(ctx, dst, src, l) }
    }

    fn modes() -> (c_int, c_int, c_int, c_int) {
        unsafe {
            (
                hactool_aes_mode_ecb,
                hactool_aes_mode_ctr,
                hactool_aes_mode_xts,
                hactool_aes_mode_cbc,
            )
        }
    }

    const SP800_KEY: &str = "2b7e151628aed2a6abf7158809cf4f3c";
    const SP800_PLAIN: &str = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51";

    #[test]
    fn matches_published_vectors() {
        let (ecb, ctr, _, cbc) = modes();
        // FIPS-197 C.1.
        let key = hex("000102030405060708090a0b0c0d0e0f");
        let plain = hex("00112233445566778899aabbccddeeff");
        let cipher = hex("69c4e0d86a7b0430d8cdb78070b4c55a");
        assert_eq!(run(&key, ecb, None, &plain, enc), cipher);
        assert_eq!(run(&key, ecb, None, &cipher, dec), plain);

        // SP 800-38A F.2.1 and F.5.1.
        let key = hex(SP800_KEY);
        let plain = hex(SP800_PLAIN);
        let iv = hex("000102030405060708090a0b0c0d0e0f");
        let cipher = hex("7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2");
        assert_eq!(run(&key, cbc, Some(&iv), &plain, enc), cipher);
        // Including the final block, which the Mbed TLS wrapper never wrote.
        assert_eq!(run(&key, cbc, Some(&iv), &cipher, dec), plain);
        let counter = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        let cipher = hex("874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff");
        assert_eq!(run(&key, ctr, Some(&counter), &plain, dec), cipher);

        // RFC 4493, example 2.
        let mut tag = [0u8; 16];
        unsafe {
            aes_calculate_cmac(
                tag.as_mut_ptr().cast(),
                plain.as_ptr().cast(),
                16,
                key.as_ptr().cast(),
            );
        }
        assert_eq!(tag.to_vec(), hex("070a16b46b4d4144f79bdd9dd04a287c"));
    }

    #[test]
    fn ctr_continues_from_the_next_block_on_each_call() {
        let (_, ctr, _, _) = modes();
        let key = hex(SP800_KEY);
        let plain = hex(SP800_PLAIN);
        let counter = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        let whole = run(&key, ctr, Some(&counter), &plain, dec);
        unsafe {
            let ctx = new_aes_ctx(key.as_ptr().cast(), 16, ctr);
            aes_setiv(ctx, counter.as_ptr().cast(), 16);
            // A partial block still uses up its counter value.
            let mut first = plain[..5].to_vec();
            aes_decrypt(ctx, first.as_mut_ptr().cast(), first.as_ptr().cast(), 5);
            let mut second = plain[16..].to_vec();
            aes_decrypt(ctx, second.as_mut_ptr().cast(), second.as_ptr().cast(), 16);
            free_aes_ctx(ctx);
            assert_eq!(first, whole[..5]);
            assert_eq!(second, whole[16..]);
        }
    }

    #[test]
    fn xts_matches_ieee_1619_and_numbers_sectors_big_endian() {
        let (_, _, xts, _) = modes();
        // IEEE 1619 vector 2: the tweak is the data unit number, little-endian.
        let key = [[0x11u8; 16], [0x22; 16]].concat();
        let tweak = hex("33333333330000000000000000000000");
        let plain = [0x44u8; 32];
        let cipher = hex("c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0");
        assert_eq!(run(&key, xts, Some(&tweak), &plain, enc), cipher);
        assert_eq!(run(&key, xts, Some(&tweak), &cipher, dec), plain);

        // hactool's sectors: one IEEE unit per sector, numbered big-endian.
        let data: Vec<u8> = (0..64u8).collect();
        let sectors = run(&key, xts, None, &data, |ctx, dst, src, l| unsafe {
            aes_xts_encrypt(ctx, dst, src, l, 7, 32)
        });
        for (i, sector) in sectors.chunks(32).enumerate() {
            let tweak = (7 + i as u128).to_be_bytes();
            let one = run(&key, xts, Some(&tweak), &data[i * 32..][..32], enc);
            assert_eq!(sector, one);
        }
        let back = run(&key, xts, None, &sectors, |ctx, dst, src, l| unsafe {
            aes_xts_decrypt(ctx, dst, src, l, 7, 32)
        });
        assert_eq!(back, data);
    }
}
