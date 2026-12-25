//! Stream one zero-based, immutable ELF file into its final extent. See decision 0424.
pub use crate::elf::stream::prefix_size;
use crate::{
    Error,
    elf::{Native, stream::Relocations},
    startup_accessor,
    stored::check_image,
};
use code_store::{Digest, ImageHash, Store, Verified, Writer};

/// One active reservation. A failed operation cancels the installation.
pub struct Installation<'s, 'a, 'p> {
    writer: Writer<'s, 'a>,
    relocations: Relocations<'p>,
    original: ImageHash,
    stored: ImageHash,
    failed: bool,
}

impl<'s, 'a, 'p> Installation<'s, 'a, 'p> {
    /// Reserve the whole file, check and write its prefix. Keep the prefix buffer
    /// alive until verification. Use an authenticated file size and a trusted source.
    pub fn begin(
        store: &'s Store<'a>,
        file_size: u32,
        prefix: &'p mut [u8],
    ) -> Result<Self, Error> {
        let mut writer = store.reserve(file_size).map_err(Error::Store)?;
        let address = writer
            .inspect(|bytes, execution| (bytes.as_ptr().addr() == execution).then_some(execution))
            .map_err(Error::Store)?
            .ok_or(Error::UnsupportedSplitAddressSpace)?;
        let mut original = ImageHash::default();
        original.update(prefix);
        let (prefix, relocations) = Relocations::prepare::<Native>(
            prefix,
            file_size as usize,
            address,
            startup_accessor as *const () as usize,
        )?;
        let mut stored = ImageHash::default();
        stored.update(prefix);
        writer.write(prefix).map_err(Error::Store)?;
        Ok(Self {
            writer,
            relocations,
            original,
            stored,
            failed: false,
        })
    }

    /// Supply the next ELF bytes in multiples of 16 bytes except for the last chunk.
    /// The caller can reuse the buffer after each write.
    pub fn write(&mut self, bytes: &mut [u8]) -> Result<(), Error> {
        if core::mem::replace(&mut self.failed, true) {
            return Err(Error::Store(code_store::Error::Storage));
        }
        self.original.update(bytes);
        self.relocations.apply::<Native>(bytes)?;
        self.stored.update(bytes);
        self.writer.write(bytes).map_err(Error::Store)?;
        self.failed = false;
        Ok(())
    }

    /// Verify the signed source digest, readback and the mapped ELF before activation.
    /// Save the returned digest and generation in the protected claim before activation.
    pub fn verify(self, expected: Digest) -> Result<(Verified<'s, 'a>, Digest), Error> {
        if self.failed {
            return Err(Error::Store(code_store::Error::Storage));
        }
        if self.original.finish() != expected {
            return Err(Error::SourceDigest);
        }
        let digest = self.stored.finish();
        let verified = self.writer.verify(digest).map_err(Error::Store)?;
        verified
            .inspect(|bytes, execution| check_image(bytes, execution).map(|_| ()))
            .map_err(Error::Store)??;
        Ok((verified, digest))
    }
}
