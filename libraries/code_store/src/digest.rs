//! Firmware policy for the image digest. Suite 1 permits only SHA-256.
use super::{Backend, Error, Result};
use sha2::{Digest as _, Sha256};

const SUITE: u8 = 1;
const LENGTH: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Digest([u8; LENGTH]);

impl Digest {
    /// Decode an expected digest from authenticated metadata.
    pub fn decode(suite: u8, bytes: &[u8]) -> Result<Self> {
        if suite != SUITE {
            return Err(Error::Digest);
        }
        Ok(Self(bytes.try_into().map_err(|_| Error::Digest)?))
    }

    pub(super) fn read(field: &[u8]) -> Result<Self> {
        Self::decode(field[0], &field[1..=LENGTH])
    }

    pub(super) fn encode(self, field: &mut [u8]) {
        field[0] = SUITE;
        field[1..=LENGTH].copy_from_slice(&self.0);
    }

    pub(super) fn check(
        self,
        backend: &mut dyn Backend,
        mut offset: u32,
        mut length: u32,
    ) -> Result<()> {
        let mut hash = Sha256::new();
        let mut buffer = [0; 256];
        while length != 0 {
            let count = length.min(buffer.len() as u32);
            let chunk = &mut buffer[..count as usize];
            backend.read(offset, chunk)?;
            hash.update(chunk);
            offset += count;
            length -= count;
        }
        if hash.finalize()[..] != self.0 {
            return Err(Error::Digest);
        }
        Ok(())
    }
}

/// Compute a digest incrementally with the store's firmware policy.
#[cfg(feature = "prepare_image")]
#[derive(Default)]
pub struct ImageHash(Sha256);

#[cfg(feature = "prepare_image")]
impl ImageHash {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    pub fn finish(self) -> Digest {
        Digest(self.0.finalize().into())
    }
}

#[cfg(feature = "prepare_image")]
impl Digest {
    /// Fields for a protected installation record, in the order of `Digest::decode`.
    pub fn fields(&self) -> (u8, &[u8]) {
        (SUITE, &self.0)
    }
}
