use super::VirtualFileSystem;
use crate::{ItemStatic, SaveMode, SynchronousFile};
use ::file_system::{
    AccessFlags, ControlCommand, ControlCommandIdentifier, CreateFlags, Permissions,
};
use alloc::{vec, vec::Vec};
use embedded_io_async::ErrorType;
use file_system::{Context, Flags, Inode, Path, Position, Size, StateFlags, Statistics};
use io_error::{Kind, Result};
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use users::{GroupIdentifier, UserIdentifier};

/// File structure.
///
/// This structure is used to represent a file in the virtual file system.
/// This is a wrapper around the virtual file system file identifier.
///
/// `File` does not implement `core::fmt::Write`. That trait is synchronous, and
/// the task that empties a pipe or a console can run on the same executor. A
/// wait would stop both tasks, and a write without a wait would lose text. To
/// write formatted text, format it first, then await [`File::write_line`] or
/// [`embedded_io_async::Write::write_all`].
#[derive(Debug)]
pub struct File<'a>(SynchronousFile<'a>);

impl<'a> File<'a> {
    /// Wrap an existing file for async I/O, preserving its cursor, flags and authority.
    pub const fn from_synchronous_file(file: SynchronousFile<'a>) -> Self {
        Self(file)
    }

    pub fn as_synchronous_file_mut(&mut self) -> &mut SynchronousFile<'a> {
        &mut self.0
    }
}

impl ErrorType for File<'_> {
    type Error = Kind;
}

impl embedded_io_async::Write for File<'_> {
    async fn write(&mut self, buf: &[u8]) -> core::result::Result<usize, Self::Error> {
        File::write(self, buf).await
    }

    async fn flush(&mut self) -> core::result::Result<(), Self::Error> {
        File::flush(self).await
    }
}

impl<'a> File<'a> {
    fn nonblocking(&self) -> bool {
        self.0.state().contains(StateFlags::NonBlocking)
    }

    pub(crate) fn new(
        virtual_file_system: &'a VirtualFileSystem,
        item: ItemStatic,
        flags: Flags,
        context: Context,
    ) -> Self {
        Self(SynchronousFile::new(
            virtual_file_system,
            item,
            0,
            flags,
            context,
        ))
    }

    pub(crate) const fn with_device_inode(mut self, inode: Inode) -> Self {
        self.0.device_inode = Some(inode);
        self
    }

    pub(crate) const fn with_mount(mut self, mount: u8) -> Self {
        self.0.mount = mount;
        self
    }

    pub(crate) fn with_authority(mut self, authority: task::TaskAuthority<'static>) -> Self {
        self.0.authority = Some(authority);
        self
    }

    pub async fn open(
        virtual_file_system: &'a VirtualFileSystem,
        task: task::TaskIdentifier,
        path: impl AsRef<Path>,
        flags: Flags,
    ) -> Result<Self> {
        virtual_file_system.open(&path, flags, task).await
    }

    /// Open a file; a file that the call creates gets `permissions` from its
    /// creation on (see `VirtualFileSystem::open_with_permissions`).
    pub async fn open_with_permissions(
        virtual_file_system: &'a VirtualFileSystem,
        task: task::TaskIdentifier,
        path: impl AsRef<Path>,
        flags: Flags,
        permissions: Permissions,
    ) -> Result<Self> {
        virtual_file_system
            .open_with_permissions(&path.as_ref(), flags, task, permissions)
            .await
    }

    pub fn create_unnamed_pipe(
        file_system: &'a VirtualFileSystem,
        size: usize,
        status: StateFlags,
    ) -> Result<(Self, Self)> {
        file_system.create_unnamed_pipe(size, status)
    }

    pub async fn set_position(&mut self, position: &Position) -> Result<Size> {
        self.0.set_position(position)
    }

    // - Operations

    pub fn write(&mut self, buffer: &[u8]) -> impl Future<Output = Result<usize>> {
        self.write_with_offset(buffer, None)
    }

    /// Transfer at an explicit offset without changing this opening's cursor.
    pub fn write_at(&mut self, buffer: &[u8], offset: Size) -> impl Future<Output = Result<usize>> {
        self.write_with_offset(buffer, Some(offset))
    }

    /// Transfer using an explicit offset, or the opening's cursor when absent.
    #[inline(never)]
    pub fn write_with_offset(
        &mut self,
        buffer: &[u8],
        offset: Option<Size>,
    ) -> SingleCopy<impl Future<Output = Result<usize>>> {
        single_copy(self.write_with_offset_body(buffer, offset))
    }

    async fn write_with_offset_body(
        &mut self,
        buffer: &[u8],
        offset: Option<Size>,
    ) -> Result<usize> {
        if self.nonblocking() {
            return match offset {
                Some(offset) => self.0.write_at(buffer, offset),
                None => self.0.write(buffer),
            };
        }
        crate::operation::write(&mut self.0, buffer, offset, true).await
    }

    /// Fill the entire slice, returning an I/O error on premature EOF.
    /// Close explicitly on success or failure; preserve the I/O error if close
    /// also fails.
    pub async fn read_slice_from_path(
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        buffer: &mut [u8],
    ) -> Result<()> {
        Self::read_slice_from_path_inner(virtual_file_system, task, path.as_ref(), buffer, false)
            .await
    }

    /// Fill the entire slice from a mounted character device. A missing device
    /// or an opened handle of another kind returns `UnavailableDriver`.
    pub async fn read_slice_from_character_device(
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        buffer: &mut [u8],
    ) -> Result<()> {
        Self::read_slice_from_path_inner(virtual_file_system, task, path.as_ref(), buffer, true)
            .await
    }

    #[inline(never)]
    fn read_slice_from_path_inner(
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        path: &Path,
        buffer: &mut [u8],
        require_character_device: bool,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(Self::read_slice_from_path_inner_body(
            virtual_file_system,
            task,
            path,
            buffer,
            require_character_device,
        ))
    }

    async fn read_slice_from_path_inner_body(
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        path: &Path,
        buffer: &mut [u8],
        require_character_device: bool,
    ) -> Result<()> {
        let mut file = match File::open(
            virtual_file_system,
            task,
            path,
            Flags::new(AccessFlags::Read, None, None),
        )
        .await
        {
            Err(Kind::NotFound | Kind::StaleHandle) if require_character_device => {
                return Err(Kind::DeviceUnavailable);
            }
            opened => opened?,
        };

        let result = async {
            if require_character_device && !matches!(file.0.item, ItemStatic::CharacterDevice(_)) {
                return Err(Kind::DeviceUnavailable);
            }
            let mut offset = 0;
            while offset < buffer.len() {
                let count = file.read(&mut buffer[offset..]).await?;
                if count == 0 {
                    return Err(Kind::InputOutput);
                }
                offset += count;
            }
            Ok(())
        }
        .await;
        let close = file.close(virtual_file_system).await;
        result.and(close)
    }

    pub async fn read_from_path(
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
        buffer: &mut Vec<u8>,
    ) -> Result<()> {
        Self::read_from_path_inner(virtual_file_system, task, path.as_ref(), buffer).await
    }

    #[inline(never)]
    fn read_from_path_inner(
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        path: &Path,
        buffer: &mut Vec<u8>,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(Self::read_from_path_inner_body(
            virtual_file_system,
            task,
            path,
            buffer,
        ))
    }

    async fn read_from_path_inner_body(
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        path: &Path,
        buffer: &mut Vec<u8>,
    ) -> Result<()> {
        buffer.clear();

        let mut file = File::open(
            virtual_file_system,
            task,
            path,
            Flags::new(AccessFlags::Read, None, None),
        )
        .await?;

        let result = file.read_to_end(buffer, 256).await.map(|_| ());
        let close = file.close(virtual_file_system).await;
        result.and(close)
    }

    /// Write the entire buffer, retrying short writes and rejecting zero progress.
    /// Close explicitly on success or failure.
    ///
    /// The open truncates the file. The function writes the buffer in slices
    /// of at most 32 KiB and can yield to the executor between two slices
    /// (decision 0360). Until it returns, another task can therefore read a
    /// file that holds only the first slices. If the future is dropped after
    /// such a yield, the file keeps that partial content. A buffer of at most
    /// 32 KiB is written without a yield after the truncation.
    pub async fn write_to_path(
        virtual_file_system: &VirtualFileSystem,
        task: task::TaskIdentifier,
        path: impl AsRef<Path>,
        buffer: &[u8],
    ) -> Result<()> {
        Self::write_to_path_inner(virtual_file_system, task, path.as_ref(), buffer).await
    }

    #[inline(never)]
    fn write_to_path_inner(
        virtual_file_system: &VirtualFileSystem,
        task: task::TaskIdentifier,
        path: &Path,
        buffer: &[u8],
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(Self::write_to_path_inner_body(
            virtual_file_system,
            task,
            path,
            buffer,
        ))
    }

    async fn write_to_path_inner_body(
        virtual_file_system: &VirtualFileSystem,
        task: task::TaskIdentifier,
        path: &Path,
        buffer: &[u8],
    ) -> Result<()> {
        let mut file = File::open(
            virtual_file_system,
            task,
            path,
            Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
        )
        .await?;

        let result = async {
            let mut offset = 0;
            while offset < buffer.len() {
                let end = offset
                    .saturating_add(crate::cooperative::WRITE_CHUNK_SIZE)
                    .min(buffer.len());
                // The file is blocking. The first write is not charged, so
                // it cannot yield: no other task on this executor sees the
                // file between the truncation and the first write.
                let count =
                    crate::operation::write(&mut file.0, &buffer[offset..end], None, offset != 0)
                        .await?;
                if count == 0 {
                    return Err(Kind::WriteZero);
                }
                offset += count;
            }
            Ok(())
        }
        .await;
        let close = file.close(virtual_file_system).await;
        result.and(close)
    }

    /// Create or replace the file at `path` with `contents` in one step: a power
    /// cut leaves the previous file or the complete new one. Use it for each
    /// record of at most 4,096 bytes ([`file_system::MAXIMUM_SAVE_SIZE`]).
    ///
    /// This is a promise of the file system that has the file. LittleFS gives
    /// it. A file system without such an operation, for example the file system
    /// in memory, returns `Unsupported` and changes nothing.
    ///
    /// The rights are those of an open that creates and truncates:
    ///
    /// - A new file needs the write and search rights on its directory. It gets
    ///   the user and the primary group of the task.
    /// - A replacement needs the write right on the file. It keeps the user, the
    ///   group and the creation time. Only the owner or root can change the
    ///   permissions. Use [`SaveMode::CreateNew`] when the file must belong to
    ///   the caller.
    /// - Only root can store the set-user and set-group bits. A save by another
    ///   user clears them.
    /// - A final symbolic link is not followed.
    ///
    /// A file that is open for reading keeps the previous contents until it
    /// closes. The call holds the namespace lock and does not yield while it
    /// writes.
    ///
    /// # Errors
    ///
    /// After [`Kind::InvalidState`], the volume holds the previous or the new
    /// file: read the file again before you rely on one of them. After each
    /// other error, it holds the previous file.
    ///
    /// - [`Kind::Unsupported`]: the file system cannot save in one step.
    /// - [`Kind::AlreadyExists`]: the mode is [`SaveMode::CreateNew`] and the
    ///   path has an entry.
    /// - [`Kind::SymlinkLoop`], [`Kind::IsADirectory`], [`Kind::InvalidArgument`]:
    ///   the entry is a symbolic link, a directory or a device.
    /// - [`Kind::ResourceBusy`]: the file is open for writing, or the storage
    ///   shuts down. A caller that tries again needs a limit.
    /// - [`Kind::DeviceUnavailable`]: the file is new and the clock has no UTC.
    ///   An open that creates a file gives the same error. A replacement keeps
    ///   its times instead.
    /// - [`Kind::FileTooLarge`]: `contents` is too long.
    /// - [`Kind::PermissionDenied`]: a right is missing, or `permissions`
    ///   differs from the stored ones and the user is not the owner.
    pub fn save(
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        path: &impl AsRef<Path>,
        contents: &[u8],
        permissions: Permissions,
        mode: SaveMode,
    ) -> impl Future<Output = Result<()>> {
        virtual_file_system.save_file(task, path.as_ref(), contents, permissions, mode)
    }

    #[inline(never)]
    pub fn write_line(&mut self, buffer: &[u8]) -> SingleCopy<impl Future<Output = Result<usize>>> {
        single_copy(self.write_line_body(buffer))
    }

    async fn write_line_body(&mut self, buffer: &[u8]) -> Result<usize> {
        let mut written = 0;
        for part in [buffer, b"\n".as_slice()] {
            let mut offset = 0;
            while offset < part.len() {
                match self.write(&part[offset..]).await {
                    Ok(0) => return Err(Kind::WriteZero),
                    Ok(count) => {
                        offset += count;
                        written += count;
                    }
                    Err(Kind::WouldBlock) if self.nonblocking() && written > 0 => {
                        return Ok(written);
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(written)
    }

    pub fn read(&mut self, buffer: &mut [u8]) -> impl Future<Output = Result<usize>> {
        self.read_with_offset(buffer, None)
    }

    /// Transfer at an explicit offset without changing this opening's cursor.
    pub fn read_at(
        &mut self,
        buffer: &mut [u8],
        offset: Size,
    ) -> impl Future<Output = Result<usize>> {
        self.read_with_offset(buffer, Some(offset))
    }

    /// Transfer using an explicit offset, or the opening's cursor when absent.
    #[inline(never)]
    pub fn read_with_offset(
        &mut self,
        buffer: &mut [u8],
        offset: Option<Size>,
    ) -> SingleCopy<impl Future<Output = Result<usize>>> {
        single_copy(self.read_with_offset_body(buffer, offset))
    }

    async fn read_with_offset_body(
        &mut self,
        buffer: &mut [u8],
        offset: Option<Size>,
    ) -> Result<usize> {
        if self.nonblocking() {
            return match offset {
                Some(offset) => self.0.read_at(buffer, offset),
                None => self.0.read(buffer),
            };
        }
        crate::operation::read(&mut self.0, buffer, offset).await
    }

    pub async fn read_to_end(&mut self, buffer: &mut Vec<u8>, chunk_size: usize) -> Result<usize> {
        if chunk_size == 0 {
            return Err(Kind::InvalidArgument);
        }
        let mut chunk = vec![0; chunk_size];
        let mut total = 0;
        loop {
            match self.read(&mut chunk).await {
                Ok(0) => return Ok(total),
                Ok(count) => {
                    buffer.extend_from_slice(&chunk[..count]);
                    total += count;
                }
                Err(Kind::WouldBlock) if self.nonblocking() && total > 0 => {
                    return Ok(total);
                }
                Err(error) => return Err(error),
            }
        }
    }

    pub async fn flush(&mut self) -> Result<()> {
        if self.nonblocking() {
            return self.0.flush();
        }
        crate::operation::flush(&mut self.0).await
    }

    pub async fn duplicate(&self) -> Result<Self> {
        Ok(Self(self.0.duplicate()?))
    }

    pub async fn get_statistics(&mut self) -> Result<Statistics> {
        self.0.get_statistics()
    }

    pub async fn set_owner(
        &mut self,
        user: Option<UserIdentifier>,
        group: Option<GroupIdentifier>,
    ) -> Result<()> {
        self.0.set_owner(user, group)
    }

    pub async fn set_permissions(&mut self, permissions: Permissions) -> Result<()> {
        self.0.set_permissions(permissions)
    }

    pub async fn control<C>(&mut self, _command: C, argument: &C::Input) -> Result<C::Output>
    where
        C: ControlCommand,
        C::Output: Default,
    {
        let mut output = C::Output::default();
        self.control_raw(
            C::IDENTIFIER,
            shared::AnyByLayout::from(argument),
            shared::AnyByLayout::from_mutable(&mut output),
        )
        .await?;
        Ok(output)
    }

    /// Submit an opaque descriptor command with caller-owned payloads. A
    /// blocking descriptor waits when the command needs hardware progress.
    pub fn control_raw(
        &mut self,
        command: ControlCommandIdentifier,
        input: &shared::AnyByLayout,
        output: &mut shared::AnyByLayout,
    ) -> impl Future<Output = Result<()>> {
        let nonblocking = self.nonblocking();
        crate::operation::control_raw(&mut self.0, command, input, output, nonblocking)
    }

    pub fn get_access(&self) -> Result<AccessFlags> {
        Ok(self.0.flags.get_access())
    }

    pub async fn close(self, virtual_file_system: &VirtualFileSystem) -> io_error::Result<()> {
        self.0.close(virtual_file_system)
    }

    pub fn into_synchronous_file(self) -> SynchronousFile<'a> {
        self.0
    }
}

pub struct FileControlIterator<'a, C> {
    file: &'a mut File<'a>,
    get_command: C,
    index: usize,
    count: usize,
}

impl<'a, C> FileControlIterator<'a, C>
where
    C: ControlCommand<Input = usize>,
    C::Output: Default,
{
    pub async fn new<Cc>(file: &'a mut File<'a>, count_command: Cc, get_command: C) -> Result<Self>
    where
        Cc: ControlCommand<Input = (), Output = usize>,
    {
        let count: usize = file.control(count_command, &()).await?;

        Ok(Self {
            file,
            get_command,
            index: 0,
            count,
        })
    }

    pub async fn next(&mut self) -> Result<Option<C::Output>> {
        if self.index >= self.count {
            return Ok(None);
        }

        let result = self.file.control(self.get_command, &self.index).await?;

        self.index += 1;

        Ok(Some(result))
    }
}
