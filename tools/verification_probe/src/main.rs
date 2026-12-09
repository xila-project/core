#![no_std]
#![no_main]

use core::hint::black_box;
// The empty profile calls nothing, but it still links the verifier.
use verification as _;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[cfg(feature = "allocator-control")]
extern crate alloc;

/// Retained link/size probe, not runnable firmware or a package verifier.
///
/// # Safety
/// Each input pointer must reference an initialized, readable slice of the
/// given length. The slices must remain immutable for the duration of this call.
/// Keys and signatures use the package signature suite byte and payload.
/// `output` must reference 32 writable bytes not overlapping those inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn probe(
    message: *const u8,
    length: usize,
    key: *const u8,
    key_length: usize,
    signature: *const u8,
    signature_length: usize,
    output: *mut [u8; 32],
) -> u32 {
    #[allow(unused_mut)]
    let mut result = 0u32;
    black_box((
        message,
        length,
        key,
        key_length,
        signature,
        signature_length,
        output,
    ));
    #[cfg(any(feature = "sha256", feature = "ed25519"))]
    let message = unsafe { core::slice::from_raw_parts(message, length) };
    #[cfg(feature = "sha256")]
    {
        let mut hash = verification::Sha256Verifier::new();
        for chunk in message.chunks(512) {
            if hash.update(chunk).is_err() {
                return 1;
            }
        }
        match hash.finalize() {
            Ok(digest) => unsafe { output.write(digest) },
            Err(_) => return 1,
        }
    }
    #[cfg(feature = "ed25519")]
    {
        let key = unsafe { core::slice::from_raw_parts(key, key_length) };
        let signature = unsafe { core::slice::from_raw_parts(signature, signature_length) };
        result |= match verification::SuitePublicKey::from_bytes(key) {
            Ok(key) => {
                if key
                    .verify_document(b"XILA-VERIFICATION-PROBE-V1\0", message, signature)
                    .is_ok()
                {
                    0
                } else {
                    2
                }
            }
            Err(_) => 3,
        };
    }
    #[cfg(feature = "allocator-control")]
    {
        black_box(alloc::boxed::Box::new(black_box(length)));
    }
    black_box(result)
}
