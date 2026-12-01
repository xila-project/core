use alloc::boxed::Box;
use device::hash::{self, HashAlgorithm, SET_ALGORITHM};
use file_system::{
    BaseOperations, CharacterDevice, Context, ControlCommand, ControlCommandIdentifier,
    MountOperations, Size,
};
use io_error::{Kind, Result};
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512, Sha512_224, Sha512_256, digest::DynDigest};
use shared::AnyByLayout;

/// A [`DynDigest`] whose state can be overwritten in place.
///
/// Hashing a password leaves the absorbed bytes in the hasher state, so every
/// copy of that state (the per-open context, the temporary clone used to
/// finalize a read) must be wiped before it is released.
trait WipingDigest: DynDigest {
    /// Overwrite the absorbed input in place and restart from the initial state.
    fn wipe(&mut self);

    /// Clone the hasher into a new boxed [`WipingDigest`].
    fn box_clone_wiping(&self) -> Box<dyn WipingDigest>;
}

macro_rules! wiping_digest {
    ($($hasher:ty),+ $(,)?) => {
        $(
            impl WipingDigest for $hasher {
                fn wipe(&mut self) {
                    // Assigning a fresh hasher drops the old state, and the
                    // `zeroize` feature of `sha2` overwrites that state on drop,
                    // so the compiler cannot remove the clearing.
                    *self = Self::default();
                }

                fn box_clone_wiping(&self) -> Box<dyn WipingDigest> {
                    Box::new(self.clone())
                }
            }
        )+
    };
}

wiping_digest!(Sha224, Sha256, Sha384, Sha512, Sha512_224, Sha512_256);

struct HashDeviceContext {
    hasher: Box<dyn WipingDigest>,
}

impl Clone for HashDeviceContext {
    fn clone(&self) -> Self {
        Self {
            hasher: self.hasher.box_clone_wiping(),
        }
    }
}

unsafe impl Send for HashDeviceContext {}
unsafe impl Sync for HashDeviceContext {}

impl HashDeviceContext {
    fn new(algorithm: HashAlgorithm) -> Result<Self> {
        let hasher: Box<dyn WipingDigest> = match algorithm {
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
}

pub struct HashDevice;

impl BaseOperations for HashDevice {
    fn open(&self, context: &mut Context) -> Result<()> {
        context.set_private_data(Box::new(HashDeviceContext::new(HashAlgorithm::Sha256)?));
        Ok(())
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        if let Some(mut hash_context) = context.take_private_data_of_type::<HashDeviceContext>() {
            hash_context.hasher.wipe();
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
            let mut hasher = hash_context.hasher.box_clone_wiping();
            hasher
                .finalize_into_reset(output)
                .map_err(|_| Kind::InvalidArgument)?;
            // The clone held the absorbed input: clear it before releasing it.
            hasher.wipe();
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
                    // Wiping replaces the state with a fresh hasher, so the
                    // absorbed input is overwritten and the device is reset.
                    hash_context.hasher.wipe();
                    Ok(())
                }
                hash::SET_ALGORITHM::IDENTIFIER => {
                    let algorithm = HashAlgorithm::try_from(*SET_ALGORITHM::cast_input(input)?)?;

                    // Replacing the context drops the previous hasher, which
                    // overwrites its state on drop.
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
    use super::*;
    use core::task::{Poll, Waker};
    use file_system::{BaseOperations, ControlCommand};
    use portable_atomic::{AtomicUsize, Ordering};
    use portable_atomic_util::Arc;
    use sha2::digest::InvalidBufferSize;
    use shared::AnyByLayout;

    /// Test-only counters shared between a [`ProbeHasher`] and its clones.
    struct ProbeCounters {
        wipes: AtomicUsize,
        drops: AtomicUsize,
    }

    /// Test-only hasher wrapper whose wipe and drop are observable, without
    /// printing any secret.
    struct ProbeHasher {
        inner: Sha256,
        counters: Arc<ProbeCounters>,
        /// Non-zero while this instance's absorbed input has not been cleared.
        absorbed: Arc<AtomicUsize>,
    }

    impl ProbeHasher {
        fn new(counters: Arc<ProbeCounters>) -> Self {
            Self {
                inner: Sha256::new(),
                counters,
                absorbed: Arc::new(AtomicUsize::new(0)),
            }
        }

        fn clone_probe(&self) -> Self {
            Self {
                inner: self.inner.clone(),
                counters: self.counters.clone(),
                absorbed: Arc::new(AtomicUsize::new(self.absorbed.load(Ordering::SeqCst))),
            }
        }
    }

    impl Drop for ProbeHasher {
        fn drop(&mut self) {
            self.counters.drops.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl DynDigest for ProbeHasher {
        fn update(&mut self, data: &[u8]) {
            if !data.is_empty() {
                self.absorbed.store(data.len(), Ordering::SeqCst);
            }
            DynDigest::update(&mut self.inner, data);
        }

        fn finalize_into(self, buffer: &mut [u8]) -> core::result::Result<(), InvalidBufferSize> {
            // Finalize a copy so the consumed hasher keeps its semantics.
            let mut hasher = self.inner.clone();
            DynDigest::finalize_into_reset(&mut hasher, buffer)
        }

        fn finalize_into_reset(
            &mut self,
            buffer: &mut [u8],
        ) -> core::result::Result<(), InvalidBufferSize> {
            DynDigest::finalize_into_reset(&mut self.inner, buffer)
        }

        fn reset(&mut self) {
            DynDigest::reset(&mut self.inner);
        }

        fn output_size(&self) -> usize {
            DynDigest::output_size(&self.inner)
        }

        fn box_clone(&self) -> Box<dyn DynDigest> {
            Box::new(self.clone_probe())
        }
    }

    impl WipingDigest for ProbeHasher {
        fn wipe(&mut self) {
            self.counters.wipes.fetch_add(1, Ordering::SeqCst);
            self.absorbed.store(0, Ordering::SeqCst);
            self.inner = Sha256::new();
        }

        fn box_clone_wiping(&self) -> Box<dyn WipingDigest> {
            Box::new(self.clone_probe())
        }
    }

    fn probe_context() -> (Context, Arc<ProbeCounters>, Arc<AtomicUsize>) {
        let counters = Arc::new(ProbeCounters {
            wipes: AtomicUsize::new(0),
            drops: AtomicUsize::new(0),
        });
        let probe = ProbeHasher::new(counters.clone());
        let absorbed = probe.absorbed.clone();
        let context = Context::new(Some(HashDeviceContext {
            hasher: Box::new(probe),
        }));
        (context, counters, absorbed)
    }

    #[test]
    fn close_clears_the_hasher_state() {
        let device = HashDevice;
        let (mut context, counters, absorbed) = probe_context();
        let mut cx = core::task::Context::from_waker(Waker::noop());

        assert_eq!(
            device.write(&mut context, &mut cx, b"password", 0),
            Poll::Ready(Ok(8))
        );
        assert_eq!(absorbed.load(Ordering::SeqCst), 8);

        assert_eq!(device.close(&mut context), Ok(()));
        assert_eq!(counters.wipes.load(Ordering::SeqCst), 1);
        assert_eq!(absorbed.load(Ordering::SeqCst), 0);
        assert_eq!(counters.drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn reset_clears_the_hasher_state() {
        let device = HashDevice;
        let (mut context, counters, absorbed) = probe_context();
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
        assert_eq!(counters.wipes.load(Ordering::SeqCst), 1);
        assert_eq!(absorbed.load(Ordering::SeqCst), 0);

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
        let device = HashDevice;
        let (mut context, counters, absorbed) = probe_context();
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
        assert_eq!(counters.wipes.load(Ordering::SeqCst), 1);
        assert_eq!(absorbed.load(Ordering::SeqCst), 8);

        assert_eq!(
            device.read(&mut context, &mut cx, &mut buffer, 0),
            Poll::Ready(Ok(32))
        );
        assert_eq!(&buffer[..], Sha256::digest(b"password").as_slice());
        assert_eq!(counters.wipes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn reset_preserves_the_algorithm_and_only_affects_one_context() {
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
