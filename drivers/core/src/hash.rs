use alloc::boxed::Box;
use device::hash::{self, HashAlgorithm, SET_ALGORITHM};
use file_system::{
    BaseOperations, CharacterDevice, Context, ControlCommand, ControlCommandIdentifier,
    MountOperations, Size,
};
use io_error::{Kind, Result};
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512, Sha512_224, Sha512_256, digest::DynDigest};
use shared::{AnyByLayout, slice::wipe_bytes};

/// The per-open state of the hash device.
///
/// Hashing a password leaves the absorbed bytes in the hasher state, so every
/// copy of that state (the per-open context, the temporary clone used to
/// finalize a read) must be wiped before it is released.
#[derive(Clone)]
struct HashDeviceContext {
    hasher: Box<dyn DynDigest>,
}

unsafe impl Send for HashDeviceContext {}
unsafe impl Sync for HashDeviceContext {}

impl HashDeviceContext {
    fn new(algorithm: HashAlgorithm) -> Result<Self> {
        let hasher: Box<dyn DynDigest> = match algorithm {
            HashAlgorithm::Sha224 => Box::new(Sha224::new()),
            HashAlgorithm::Sha256 => Box::new(Sha256::new()),
            HashAlgorithm::Sha384 => Box::new(Sha384::new()),
            HashAlgorithm::Sha512 => Box::new(Sha512::new()),
            HashAlgorithm::Sha512_224 => Box::new(Sha512_224::new()),
            HashAlgorithm::Sha512_256 => Box::new(Sha512_256::new()),
            _ => return Err(Kind::InvalidArgument),
        };

        Ok(Self { hasher })
    }

    /// Overwrite the hasher state in place with zeroes, so the compiler cannot
    /// remove the clearing. One function clears every algorithm.
    ///
    /// The sha2 hashers are plain data: integer state words and byte buffers,
    /// no pointers. Their only `Drop` implementations (on the block buffer and
    /// on the variable-output cores) have empty bodies while the `zeroize`
    /// feature is off, so overwriting the bytes in place cannot break drop
    /// glue: the value stays valid and dropping it runs no code. If a state
    /// type ever gains real drop glue, take it out with `core::mem::replace`
    /// and a fresh state first, and clear the taken-out value instead.
    /// `size_of_val` reads the concrete hasher's size from the trait object's
    /// vtable and the pointer cast keeps only the address, so the slice below
    /// covers exactly the live hasher state.
    fn wipe(hasher: &mut dyn DynDigest) {
        #[cfg(test)]
        tests::WIPE_COUNT.fetch_add(1, portable_atomic::Ordering::Relaxed);

        let size = core::mem::size_of_val(hasher);
        // SAFETY: the slice covers exactly the live hasher state, which is
        // plain data (see above), so writing zeroes over its bytes in place is
        // sound.
        let bytes = unsafe {
            core::slice::from_raw_parts_mut((hasher as *mut dyn DynDigest) as *mut u8, size)
        };
        wipe_bytes(bytes);
    }
}

pub struct HashDevice;

impl BaseOperations for HashDevice {
    fn open(&self, context: &mut Context) -> Result<()> {
        context.set_private_data(Box::new(HashDeviceContext::new(HashAlgorithm::Sha256)?));
        Ok(())
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        if let Some(mut hash_context) = context.take_private_data_of_type::<HashDeviceContext>() {
            // Clear the state that absorbed the input before releasing it.
            HashDeviceContext::wipe(&mut *hash_context.hasher);
        }
        Ok(())
    }

    fn read(
        &self,
        context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| {
            let hash_context = context
                .get_private_data_mutable_of_type::<HashDeviceContext>()
                .ok_or(io_error::Kind::InvalidArgument)?;

            let length = hash_context.hasher.output_size();
            let output = buffer.get_mut(..length).ok_or(Kind::InvalidArgument)?;
            let mut hasher = hash_context.hasher.clone();
            hasher
                .finalize_into_reset(output)
                .map_err(|_| Kind::InvalidArgument)?;
            // The clone held the absorbed input: clear it before releasing it.
            HashDeviceContext::wipe(&mut *hasher);
            Ok(length)
        })
    }

    fn write(
        &self,
        context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| {
            let hash_context = context
                .get_private_data_mutable_of_type::<HashDeviceContext>()
                .ok_or(io_error::Kind::InvalidArgument)?;

            hash_context.hasher.update(buffer);
            Ok(buffer.len())
        })
    }

    fn control(
        &self,
        context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        _: &mut AnyByLayout,
    ) -> core::task::Poll<Result<()>> {
        file_system::ready(|| {
            let hash_context = context
                .get_private_data_mutable_of_type::<HashDeviceContext>()
                .ok_or(io_error::Kind::InvalidArgument)?;

            match command {
                hash::RESET::IDENTIFIER => {
                    // Clear the absorbed input in place, then restart from a
                    // fresh state.
                    HashDeviceContext::wipe(&mut *hash_context.hasher);
                    hash_context.hasher.reset();
                    Ok(())
                }
                hash::SET_ALGORITHM::IDENTIFIER => {
                    let algorithm = HashAlgorithm::try_from(*SET_ALGORITHM::cast_input(input)?)?;

                    // Clear the previous state in place before replacing the
                    // context: dropping a hasher does not overwrite it.
                    HashDeviceContext::wipe(&mut *hash_context.hasher);
                    *hash_context = HashDeviceContext::new(algorithm)?;
                    Ok(())
                }
                _ => Err(io_error::Kind::Unsupported),
            }
        })
    }

    fn clone_context(&self, context: &Context) -> Result<Context> {
        let hash_context = context
            .get_private_data_of_type::<HashDeviceContext>()
            .ok_or(io_error::Kind::InvalidArgument)?;

        Ok(Context::new(Some(hash_context.clone())))
    }
}

impl MountOperations for HashDevice {}

impl CharacterDevice for HashDevice {}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use core::task::{Poll, Waker};
    use file_system::{BaseOperations, ControlCommand};
    use portable_atomic::{AtomicUsize, Ordering};
    use shared::AnyByLayout;
    use std::sync::Mutex;

    /// Counts [`HashDeviceContext::wipe`] calls in unit tests.
    pub(super) static WIPE_COUNT: AtomicUsize = AtomicUsize::new(0);

    /// Serializes the tests, so that [`WIPE_COUNT`] is only read while the
    /// test holds the lock.
    static COUNT_LOCK: Mutex<()> = Mutex::new(());

    /// Locks the wipe counter and resets it, so a test can count the wipes its
    /// own device operations cause.
    fn reset_wipe_count() -> std::sync::MutexGuard<'static, ()> {
        let guard = COUNT_LOCK.lock().unwrap();
        WIPE_COUNT.store(0, Ordering::Relaxed);
        guard
    }

    /// The raw bytes of a hasher state, to check the wipe without printing any
    /// secret.
    fn hasher_state_bytes(hasher: &dyn DynDigest) -> &[u8] {
        let size = core::mem::size_of_val(hasher);
        // SAFETY: the slice covers exactly the hasher state, which is plain
        // data, and the test only reads it.
        unsafe { core::slice::from_raw_parts((hasher as *const dyn DynDigest) as *const u8, size) }
    }

    #[test]
    fn wipe_clears_every_byte_of_the_hasher_state() {
        let _guard = reset_wipe_count();
        let mut hasher: Box<dyn DynDigest> = Box::new(Sha256::new());
        DynDigest::update(&mut *hasher, b"password");
        assert!(hasher_state_bytes(&*hasher).iter().any(|byte| *byte != 0));

        HashDeviceContext::wipe(&mut *hasher);

        assert!(hasher_state_bytes(&*hasher).iter().all(|byte| *byte == 0));
        assert_eq!(WIPE_COUNT.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn close_clears_the_hasher_state() {
        let _guard = reset_wipe_count();
        let device = HashDevice;
        let mut context = Context::new_empty();
        device.open(&mut context).unwrap();
        let mut cx = core::task::Context::from_waker(Waker::noop());

        assert_eq!(
            device.write(&mut context, &mut cx, b"password", 0),
            Poll::Ready(Ok(8))
        );

        assert_eq!(device.close(&mut context), Ok(()));
        assert_eq!(WIPE_COUNT.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn reset_clears_the_hasher_state() {
        let _guard = reset_wipe_count();
        let device = HashDevice;
        let mut context = Context::new_empty();
        device.open(&mut context).unwrap();
        let mut cx = core::task::Context::from_waker(Waker::noop());

        assert_eq!(
            device.write(&mut context, &mut cx, b"password", 0),
            Poll::Ready(Ok(8))
        );
        assert_eq!(
            device.control(
                &mut context,
                &mut cx,
                hash::RESET::IDENTIFIER,
                AnyByLayout::NONE,
                AnyByLayout::NONE,
            ),
            Poll::Ready(Ok(()))
        );
        assert_eq!(WIPE_COUNT.load(Ordering::Relaxed), 1);

        // The reset context still hashes from scratch.
        let mut buffer = [0; 32];
        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(32))
        );
        assert_eq!(&buffer[..], Sha256::digest(b"").as_slice());
    }

    #[test]
    fn read_clears_its_temporary_clone_but_not_the_context() {
        let _guard = reset_wipe_count();
        let device = HashDevice;
        let mut context = Context::new_empty();
        device.open(&mut context).unwrap();
        let mut cx = core::task::Context::from_waker(Waker::noop());

        assert_eq!(
            device.write(&mut context, &mut cx, b"password", 0),
            Poll::Ready(Ok(8))
        );
        let mut buffer = [0; 32];
        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(32))
        );
        assert_eq!(&buffer[..], Sha256::digest(b"password").as_slice());
        // Only the clone used for the read was wiped.
        assert_eq!(WIPE_COUNT.load(Ordering::Relaxed), 1);

        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(32))
        );
        assert_eq!(&buffer[..], Sha256::digest(b"password").as_slice());
        assert_eq!(WIPE_COUNT.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn reset_preserves_the_algorithm_and_only_affects_one_context() {
        let _guard = reset_wipe_count();
        let device = HashDevice;
        let mut context = Context::new_empty();
        let mut separate = Context::new_empty();
        let mut cx = core::task::Context::from_waker(Waker::noop());
        for context in [&mut context, &mut separate] {
            device.open(context).unwrap();
        }

        let algorithm = HashAlgorithm::Sha384 as u8;
        assert_eq!(
            device.control(
                &mut context,
                &mut cx,
                SET_ALGORITHM::IDENTIFIER,
                AnyByLayout::from(&algorithm),
                AnyByLayout::NONE,
            ),
            Poll::Ready(Ok(()))
        );
        assert_eq!(
            device.write(&mut context, &mut cx, b"data", 0),
            Poll::Ready(Ok(4))
        );
        let mut buffer = [0; 48];
        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer[..47], 0),
            Poll::Ready(Err(Kind::InvalidArgument))
        );
        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(48))
        );
        assert_eq!(&buffer[..], Sha384::digest(b"data").as_slice());

        let mut copy = device.clone_context(&context).unwrap();
        assert_eq!(
            device.control(
                &mut context,
                &mut cx,
                hash::RESET::IDENTIFIER,
                AnyByLayout::NONE,
                AnyByLayout::NONE,
            ),
            Poll::Ready(Ok(()))
        );

        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(48))
        );
        assert_eq!(&buffer[..], Sha384::digest(b"").as_slice());
        assert_eq!(
            device.read(&mut copy, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(48))
        );
        assert_eq!(&buffer[..], Sha384::digest(b"data").as_slice());
        assert_eq!(
            device.read(&mut separate, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(32))
        );
        assert_eq!(&buffer[..32], Sha256::digest(b"").as_slice());
    }

    /// Hashes `input` with `algorithm` through the device and returns the digest.
    fn device_digest(algorithm: HashAlgorithm, input: &[u8]) -> alloc::vec::Vec<u8> {
        let device = HashDevice;
        let mut context = Context::new_empty();
        let mut cx = core::task::Context::from_waker(Waker::noop());
        device.open(&mut context).unwrap();
        let identifier = algorithm as u8;
        assert_eq!(
            device.control(
                &mut context,
                &mut cx,
                SET_ALGORITHM::IDENTIFIER,
                AnyByLayout::from(&identifier),
                AnyByLayout::NONE,
            ),
            Poll::Ready(Ok(()))
        );
        if !input.is_empty() {
            assert_eq!(
                device.write(&mut context, &mut cx, input, 0),
                Poll::Ready(Ok(input.len()))
            );
        }
        let mut buffer = [0; 64];
        let Poll::Ready(Ok(length)) = device.read(&mut context, &mut cx, &mut buffer, 0) else {
            panic!("the hash read did not complete");
        };
        buffer[..length].to_vec()
    }

    #[test]
    fn every_algorithm_matches_the_reference_digest() {
        let _guard = reset_wipe_count();
        for input in [&b""[..], &b"data"[..]] {
            assert_eq!(
                device_digest(HashAlgorithm::Sha224, input),
                Sha224::digest(input).as_slice()
            );
            assert_eq!(
                device_digest(HashAlgorithm::Sha256, input),
                Sha256::digest(input).as_slice()
            );
            assert_eq!(
                device_digest(HashAlgorithm::Sha384, input),
                Sha384::digest(input).as_slice()
            );
            assert_eq!(
                device_digest(HashAlgorithm::Sha512, input),
                Sha512::digest(input).as_slice()
            );
            assert_eq!(
                device_digest(HashAlgorithm::Sha512_224, input),
                Sha512_224::digest(input).as_slice()
            );
            assert_eq!(
                device_digest(HashAlgorithm::Sha512_256, input),
                Sha512_256::digest(input).as_slice()
            );
        }
    }

    #[test]
    fn set_algorithm_rejects_an_invalid_payload_byte() {
        let _guard = reset_wipe_count();
        let device = HashDevice;
        let mut context = Context::new_empty();
        device.open(&mut context).unwrap();
        let mut cx = core::task::Context::from_waker(Waker::noop());

        let invalid = 200u8;
        assert_eq!(
            device.control(
                &mut context,
                &mut cx,
                SET_ALGORITHM::IDENTIFIER,
                AnyByLayout::from(&invalid),
                AnyByLayout::NONE,
            ),
            Poll::Ready(Err(Kind::InvalidArgument))
        );

        let valid = HashAlgorithm::Sha384 as u8;
        assert_eq!(
            device.control(
                &mut context,
                &mut cx,
                SET_ALGORITHM::IDENTIFIER,
                AnyByLayout::from(&valid),
                AnyByLayout::NONE,
            ),
            Poll::Ready(Ok(()))
        );
    }
}
