use alloc::boxed::Box;
use device::hash::{self, HashAlgorithm, SET_ALGORITHM};
use file_system::{
    BaseOperations, CharacterDevice, Context, ControlCommand, ControlCommandIdentifier,
    MountOperations, Size,
};
use io_error::{Kind, Result};
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512, Sha512_224, Sha512_256, digest::DynDigest};
use shared::AnyByLayout;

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
}

pub struct HashDevice;

impl BaseOperations for HashDevice {
    fn open(&self, context: &mut Context) -> Result<()> {
        context.set_private_data(Box::new(HashDeviceContext::new(HashAlgorithm::Sha256)?));
        Ok(())
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        context.take_private_data_of_type::<HashDeviceContext>();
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
            hash_context
                .hasher
                .clone()
                .finalize_into_reset(output)
                .map_err(|_| Kind::InvalidArgument)?;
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
                    hash_context.hasher.reset();
                    Ok(())
                }
                hash::SET_ALGORITHM::IDENTIFIER => {
                    let algorithm = HashAlgorithm::try_from(*SET_ALGORITHM::cast_input(input)?)?;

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
    use shared::AnyByLayout;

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
