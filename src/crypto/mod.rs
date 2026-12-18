// hactool's AES and SHA-256 interfaces (vendor/hactool/aes.h and sha.h), backed by RustCrypto
// instead of the vendored Mbed TLS 2.6.1, which has no hardware acceleration under MSVC or on
// ARM. These crates pick AES-NI, SHA-NI or the ARMv8 instructions at runtime. hactool's RSA
// still uses Mbed TLS: it only checks a signature or two per file.

use std::ffi::c_int;

mod cipher;
mod hash;

unsafe extern "C" {
    // C's, so hactool's stdio is flushed as with its own FATAL_ERROR.
    fn exit(status: c_int) -> !;
}

/// Reports like hactool's `FATAL_ERROR` and exits.
fn fatal(message: &str) -> ! {
    eprintln!("Error: {message}");
    unsafe { exit(1) }
}
