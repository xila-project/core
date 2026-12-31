//! Flash-write policy tests: commit counts and power-loss windows, using a
//! test block device that counts program operations and can stop writes after
//! a chosen number of them (a simulated power loss).
//!
//! A LittleFS "commit" is one metadata commit (`lfs_dir_commit`), which lands
//! as one program operation on the device in these tests. The creation of a
//! file is one commit: the name, the empty structure and the custom attributes
//! (`lfs_file_save`). The creation of a directory stores the attributes in the
//! commit that adds the directory to its parent (`lfs_mkdir_attributes`). A
//! power loss thus leaves no entry or the complete entry, and never an entry
//! without attributes.
//!
//! What the fault device models: a power cut at program-operation granularity.
//! After the cut, every later program and erase fails (the power is gone). The
//! `torn` mode additionally applies only half of the failing program's buffer
//! before failing, modelling a torn page program; LittleFS rejects such a
//! commit on the next mount through its metadata CRC and sequence numbers. The
//! commit counts asserted here assume a clean mount: after a power loss a
//! mount consistency check (`lfs_fs_forceconsistency`) can commit once.

#[cfg(test)]
use core::assert_matches;

extern crate std;

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use core::task::{Context as TaskContext, Poll};

use alloc::boxed::Box;

use file_system::{
    AccessFlags, AttributeFlags, Attributes, ControlCommand, ControlCommandIdentifier, CreateFlags,
    DirectBaseOperations, DirectBlockDevice, Flags, Kind, MemoryDevice, MountOperations, Operation,
    Path, Permissions, Size, Time, block_device,
};
use io_error::Result;
use shared::AnyByLayout;
use users::{GroupIdentifier, UserIdentifier};

use crate::{File, FileSystem, Options};

/// In-memory flash-like device: program operations are counted. After
/// `fail_after` of them, writes and erases fail and are not applied, simulating
/// a power loss. `fail_at` fails exactly one program operation and then recovers
/// (a transient I/O error, not a power loss). `torn_at` applies half of that
/// program's buffer and then fails like a power loss. `fail_read_at` with
/// `failing_read_length` fails a window of consecutive reads starting at that read,
/// then the device recovers. `damage_next` damages the next blocks that a program
/// operation uses: they accept each program operation, but do not store it.
/// `wear_out_superblock` does the same with the superblock pair. `lose_at` accepts
/// one program operation without storing it.
pub(crate) struct FaultDevice {
    inner: MemoryDevice<512>,
    progs: AtomicUsize,
    erases: AtomicUsize,
    reads: AtomicUsize,
    fail_after: AtomicUsize,
    fail_at: AtomicUsize,
    lose_at: AtomicUsize,
    fail_erase_at: AtomicUsize,
    torn_at: AtomicUsize,
    fail_read_at: AtomicUsize,
    failing_read_length: AtomicUsize,
    failed: AtomicBool,
    damage_count: AtomicUsize,
    damaged_blocks: std::sync::Mutex<alloc::vec::Vec<Size>>,
    worn_superblock: AtomicBool,
}

impl FaultDevice {
    pub(crate) fn new(size: usize) -> &'static Self {
        Box::leak(Box::new(Self {
            inner: MemoryDevice::<512>::new(size),
            progs: AtomicUsize::new(0),
            erases: AtomicUsize::new(0),
            reads: AtomicUsize::new(0),
            fail_after: AtomicUsize::new(usize::MAX),
            fail_at: AtomicUsize::new(usize::MAX),
            lose_at: AtomicUsize::new(usize::MAX),
            fail_erase_at: AtomicUsize::new(usize::MAX),
            torn_at: AtomicUsize::new(usize::MAX),
            fail_read_at: AtomicUsize::new(usize::MAX),
            failing_read_length: AtomicUsize::new(1),
            failed: AtomicBool::new(false),
            damage_count: AtomicUsize::new(0),
            damaged_blocks: Default::default(),
            worn_superblock: AtomicBool::new(false),
        }))
    }

    pub(crate) fn progs(&self) -> usize {
        self.progs.load(Ordering::SeqCst)
    }

    pub(crate) fn reset_progs(&self) {
        self.progs.store(0, Ordering::SeqCst);
    }

    pub(crate) fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    pub(crate) fn reset_reads(&self) {
        self.reads.store(0, Ordering::SeqCst);
    }

    /// Simulate a power loss after `count` program operations.
    pub(crate) fn fail_after(&self, count: usize) {
        self.fail_after.store(count, Ordering::SeqCst);
    }

    /// Fail exactly the `count`-th program operation, then recover.
    pub(crate) fn fail_at(&self, count: usize) {
        self.fail_at.store(count, Ordering::SeqCst);
    }

    /// Accept the `count`-th program operation, but do not store it.
    fn lose_at(&self, count: usize) {
        self.lose_at.store(count, Ordering::SeqCst);
    }

    /// Fail exactly the erase number `count` since the creation of the device,
    /// then recover.
    fn fail_erase_at(&self, count: usize) {
        self.fail_erase_at.store(count, Ordering::SeqCst);
    }

    /// Apply half of the `count`-th program's buffer, then lose power.
    fn torn_at(&self, count: usize) {
        self.torn_at.store(count, Ordering::SeqCst);
    }

    /// Fail the `count`-th read and the `len` reads after it (a transient read
    /// error window), then recover.
    pub(crate) fn fail_read_at(&self, count: usize) {
        self.fail_read_at.store(count, Ordering::SeqCst);
    }

    fn fail_read_window(&self, count: usize, len: usize) {
        self.fail_read_at.store(count, Ordering::SeqCst);
        self.failing_read_length.store(len, Ordering::SeqCst);
    }

    /// Damage the next `count` blocks that a program operation uses, except the
    /// superblock pair, which LittleFS cannot move.
    pub(crate) fn damage_next(&self, count: usize) {
        self.damage_count.store(count, Ordering::SeqCst);
    }

    /// Damage these blocks.
    pub(crate) fn damage(&self, blocks: impl Iterator<Item = Size>) {
        self.damaged_blocks.lock().unwrap().extend(blocks);
    }

    fn wear_out_superblock(&self) {
        self.worn_superblock.store(true, Ordering::SeqCst);
    }

    fn is_damaged(&self, position: Size) -> bool {
        let block = position / 512;
        if block <= 1 && self.worn_superblock.load(Ordering::SeqCst) {
            return true;
        }
        let mut damaged_blocks = self.damaged_blocks.lock().unwrap();
        if damaged_blocks.contains(&block) {
            return true;
        }
        let damaged = block > 1 && damaged_blocks.len() < self.damage_count.load(Ordering::SeqCst);
        if damaged {
            damaged_blocks.push(block);
        }
        damaged
    }

    pub(crate) fn allow_all(&self) {
        self.damage_count.store(0, Ordering::SeqCst);
        self.damaged_blocks.lock().unwrap().clear();
        self.fail_after.store(usize::MAX, Ordering::SeqCst);
        self.fail_at.store(usize::MAX, Ordering::SeqCst);
        self.lose_at.store(usize::MAX, Ordering::SeqCst);
        self.fail_erase_at.store(usize::MAX, Ordering::SeqCst);
        self.torn_at.store(usize::MAX, Ordering::SeqCst);
        self.fail_read_at.store(usize::MAX, Ordering::SeqCst);
        self.failing_read_length.store(1, Ordering::SeqCst);
        self.failed.store(false, Ordering::SeqCst);
    }
}

impl DirectBaseOperations for FaultDevice {
    fn read(
        &self,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        position: Size,
    ) -> Poll<Result<usize>> {
        let count = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
        let start = self.fail_read_at.load(Ordering::SeqCst);
        if start != usize::MAX
            && count >= start
            && count - start < self.failing_read_length.load(Ordering::SeqCst)
        {
            // Transient read error: the device keeps working afterwards.
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        self.inner.read(cx, buffer, position)
    }

    fn write(
        &self,
        cx: &mut TaskContext<'_>,
        buffer: &[u8],
        position: Size,
    ) -> Poll<Result<usize>> {
        let count = self.progs.fetch_add(1, Ordering::SeqCst) + 1;
        if self.failed.load(Ordering::SeqCst) {
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        if count > self.fail_after.load(Ordering::SeqCst) {
            self.failed.store(true, Ordering::SeqCst);
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        if count == self.fail_at.load(Ordering::SeqCst) {
            // Transient error: the device keeps working afterwards.
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        if count == self.torn_at.load(Ordering::SeqCst) {
            // Torn program: half of the buffer lands, then the power is gone.
            let half = &buffer[..buffer.len() / 2];
            let applied = self.inner.write(cx, half, position);
            self.failed.store(true, Ordering::SeqCst);
            if let Poll::Ready(Err(error)) = applied {
                return Poll::Ready(Err(error));
            }
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        if count == self.lose_at.load(Ordering::SeqCst) || self.is_damaged(position) {
            return Poll::Ready(Ok(buffer.len()));
        }
        self.inner.write(cx, buffer, position)
    }

    fn control(
        &self,
        cx: &mut TaskContext<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        if command == block_device::ERASE::IDENTIFIER {
            // After the power cut, erases fail too.
            if self.failed.load(Ordering::SeqCst) {
                return Poll::Ready(Err(io_error::Kind::InputOutput));
            }
            let count = self.erases.fetch_add(1, Ordering::SeqCst) + 1;
            if count == self.fail_erase_at.load(Ordering::SeqCst) {
                return Poll::Ready(Err(io_error::Kind::InputOutput));
            }
            let range = block_device::ERASE::cast_input(input)?;
            let block = alloc::vec![0u8; range.size as usize];
            // Zero the block directly on the inner device: an erase is not a
            // program operation and does not count towards the commit limit.
            return match self.inner.write(cx, &block, range.position) {
                Poll::Ready(Ok(_)) => Poll::Ready(Ok(())),
                Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
                Poll::Pending => Poll::Pending,
            };
        }
        self.inner.control(cx, command, input, output)
    }

    fn cancel_operation(&self, _operation: Operation) {}
}

impl MountOperations for FaultDevice {}
impl DirectBlockDevice for FaultDevice {}

const CACHE_SIZE: usize = 256;
const DEVICE_SIZE: usize = 512 * 128;

fn options() -> Options {
    Options::new(CACHE_SIZE)
}

fn format_and_mount(device: &'static FaultDevice) -> FileSystem {
    FileSystem::format(device, options()).unwrap();
    FileSystem::new(device, options()).unwrap()
}

fn creation_attributes() -> Attributes {
    Attributes::new()
        .set_user(UserIdentifier::new(42))
        .set_group(GroupIdentifier::new(43))
        .set_permissions(Permissions::USER_READ_WRITE)
        .set_creation(Time::new(1_000))
        .set_modification(Time::new(2_000))
        .set_access(Time::new(3_000))
        .set_status(Time::new(4_000))
        .set_kind(Kind::File)
}

fn owner_mask() -> AttributeFlags {
    AttributeFlags::User | AttributeFlags::Group | AttributeFlags::Permissions
}

fn read_owner(path: &Path, fs: &FileSystem) -> Result<Attributes> {
    let mut attributes = Attributes::new().set_mask(owner_mask());
    file_system::FileSystemOperations::get_attributes(fs, path, &mut attributes)?;
    Ok(attributes)
}

/// After a power cut during a create, remount and classify the entry: absent,
/// or complete with exactly the requested attributes. An entry without
/// attributes is an error.
fn classify_after_cut(device: &'static FaultDevice, path: &Path) -> CutState {
    device.allow_all();
    let fs = FileSystem::new(device, options()).unwrap();
    let state = match read_owner(path, &fs) {
        Err(io_error::Kind::NotFound) => CutState::Absent,
        Ok(attributes) => {
            assert_eq!(attributes.get_user(), Some(&UserIdentifier::new(42)));
            assert_eq!(attributes.get_group(), Some(&GroupIdentifier::new(43)));
            assert_eq!(
                attributes.get_permissions(),
                Some(&Permissions::USER_READ_WRITE)
            );
            CutState::Complete
        }
        Err(error) => panic!("unexpected error after power loss: {error:?}"),
    };
    std::mem::forget(fs);
    state
}

enum CutState {
    Absent,
    Complete,
}

#[test]
fn create_commits_file_and_attributes_together() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/file");

    device.reset_progs();
    let before = device.progs();
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();
    // Two commits: the reservation of inodes (the first create of a mount),
    // then the name, the empty structure and the attributes.
    assert_eq!(device.progs() - before, 2);

    let attributes = read_owner(path, &fs).unwrap();
    assert_eq!(attributes.get_user(), Some(&UserIdentifier::new(42)));
    assert_eq!(attributes.get_group(), Some(&GroupIdentifier::new(43)));
    assert_eq!(
        attributes.get_permissions(),
        Some(&Permissions::USER_READ_WRITE)
    );

    let mut times = Attributes::new().set_mask(
        AttributeFlags::CreationTime
            | AttributeFlags::ModificationTime
            | AttributeFlags::AccessTime
            | AttributeFlags::StatusTime
            | AttributeFlags::Kind,
    );
    file_system::FileSystemOperations::get_attributes(&fs, path, &mut times).unwrap();
    assert_eq!(times.get_creation(), Some(&Time::new(1_000)));
    assert_eq!(times.get_modification(), Some(&Time::new(2_000)));
    assert_eq!(times.get_access(), Some(&Time::new(3_000)));
    assert_eq!(times.get_status(), Some(&Time::new(4_000)));
    assert_eq!(times.get_kind(), Some(&Kind::File));
}

/// LittleFS searches an attribute from the end of the log to its start. The
/// reads must fill the cache, not get each tag alone.
#[test]
fn search_for_an_old_attribute_needs_few_reads() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    for name in ["/old", "/new"] {
        let path = Path::new(name);
        file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();
    }
    let set = |value: u8| {
        fs.operation(|native| {
            crate::convert_result(unsafe {
                crate::littlefs::lfs_setattr(
                    native,
                    c"/new".as_ptr(),
                    9,
                    (&raw const value).cast(),
                    1,
                )
            })
        })
        .unwrap();
    };
    (0..6).for_each(set);

    device.reset_reads();
    read_owner(Path::new("/old"), &fs).unwrap();
    assert!(device.reads() <= 5, "{} reads", device.reads());
}

#[test]
fn create_rejects_unsupported_attribute_masks() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/file");
    for mask in [AttributeFlags::Size, AttributeFlags::Links] {
        let attributes = Attributes::new().set_size(8).set_links(2).set_mask(mask);
        assert_eq!(
            file_system::FileSystemOperations::create_file(&fs, path, &attributes),
            Err(io_error::Kind::Unsupported)
        );
    }
}

#[test]
fn open_for_write_without_write_costs_no_commit() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/file");
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();

    // Open for writing and close without writing: no metadata commit.
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        file.close(native)
    })
    .unwrap();
    assert_eq!(device.progs(), 0);

    // A zero-byte write is not a mutation either.
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        assert_eq!(file.write(native, &[], 0).unwrap(), 0);
        file.close(native)
    })
    .unwrap();
    assert_eq!(device.progs(), 0);

    // A read-only open and close never commits.
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::Read.into()).unwrap();
        file.close(native)
    })
    .unwrap();
    assert_eq!(device.progs(), 0);

    // Write plus close: exactly one commit, carrying data and attributes.
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        assert_eq!(file.write(native, b"payload", 0).unwrap(), 7);
        file.close(native)
    })
    .unwrap();
    assert_eq!(device.progs(), 1);

    // Write, explicit flush, close: still one commit (the close is a no-op).
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        assert_eq!(file.write(native, b"more", 7).unwrap(), 4);
        file.flush(native)?;
        file.close(native)
    })
    .unwrap();
    assert_eq!(device.progs(), 1);

    // Metadata change on a handle with pending data rides along with the data
    // commit instead of adding another one.
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        assert_eq!(file.write(native, b"x", 0).unwrap(), 1);
        file.set_attributes(
            native,
            &Attributes::new().set_permissions(Permissions::ALL_READ_WRITE),
        )?;
        file.close(native)
    })
    .unwrap();
    assert_eq!(device.progs(), 1);
    let attributes = read_owner(path, &fs).unwrap();
    assert_eq!(
        attributes.get_permissions(),
        Some(&Permissions::ALL_READ_WRITE)
    );
}

#[test]
fn several_writes_with_time_touch_then_close_is_one_commit() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/file");
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();

    // The VFS records the modification time on the handle after the first
    // write; here each write is followed by such a metadata update. All of
    // them ride along with the single data commit on close: LittleFS sets
    // LFS_F_WRITING (not only LFS_F_DIRTY) on write, and both count as
    // pending, so no intermediate sync happens.
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        for index in 0..20u64 {
            assert_eq!(file.write(native, b"x", index).unwrap(), 1);
            file.set_attributes(
                native,
                &Attributes::new()
                    .set_modification(Time::new(10_000 + index))
                    .set_status(Time::new(10_000 + index)),
            )?;
        }
        file.close(native)
    })
    .unwrap();
    assert_eq!(device.progs(), 1);

    let mut times = Attributes::new().set_mask(AttributeFlags::ModificationTime);
    file_system::FileSystemOperations::get_attributes(&fs, path, &mut times).unwrap();
    assert_eq!(times.get_modification(), Some(&Time::new(10_019)));
}

#[test]
fn clean_handle_close_does_not_revert_pending_times_of_another_handle() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/file");
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();

    fs.operation(|native| {
        // Handle A: truncate open, then record new times. Both stay pending on
        // A until its close commits them.
        let flags = Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Truncate), None);
        let mut a = File::lookup(native, path, flags).unwrap();
        a.set_attributes(
            native,
            &Attributes::new()
                .set_modification(Time::new(9_000))
                .set_status(Time::new(9_000)),
        )?;
        // Handle B: read-only open and close. B has no pending state; its close
        // must not publish its stale attribute copy over A's pending times.
        let mut b = File::lookup(native, path, AccessFlags::Read.into()).unwrap();
        b.close(native)?;
        a.close(native)
    })
    .unwrap();

    let mut times = Attributes::new().set_mask(AttributeFlags::ModificationTime);
    file_system::FileSystemOperations::get_attributes(&fs, path, &mut times).unwrap();
    assert_eq!(times.get_modification(), Some(&Time::new(9_000)));
}

#[test]
fn truncate_open_updates_times_in_the_same_commit() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/file");
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        file.write(native, b"payload", 0)?;
        file.close(native)
    })
    .unwrap();

    // Open with O_TRUNC and record the mutation time on the handle: the
    // truncation and the new modification time are committed together.
    device.reset_progs();
    fs.operation(|native| {
        let flags = Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Truncate), None);
        let mut file = File::lookup(native, path, flags).unwrap();
        file.set_attributes(
            native,
            &Attributes::new()
                .set_modification(Time::new(9_000))
                .set_status(Time::new(9_000)),
        )?;
        file.close(native)
    })
    .unwrap();
    assert_eq!(device.progs(), 1);

    let mut times = Attributes::new().set_mask(AttributeFlags::ModificationTime);
    file_system::FileSystemOperations::get_attributes(&fs, path, &mut times).unwrap();
    assert_eq!(times.get_modification(), Some(&Time::new(9_000)));
    let mut size = Attributes::new().set_mask(AttributeFlags::Size);
    file_system::FileSystemOperations::get_attributes(&fs, path, &mut size).unwrap();
    assert_eq!(size.get_size(), Some(&0));
}

#[test]
fn create_directory_commits_attributes_with_the_entry() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/directory");

    let attributes = Attributes::new()
        .set_user(UserIdentifier::new(7))
        .set_group(GroupIdentifier::new(8))
        .set_permissions(Permissions::DIRECTORY_DEFAULT)
        .set_modification(Time::new(5_000))
        .set_kind(Kind::Directory);

    device.reset_progs();
    let before = device.progs();
    let erases_before = device.erases.load(Ordering::SeqCst);
    file_system::FileSystemOperations::create_directory(&fs, path, &attributes).unwrap();
    // The first create of a mount reserves inodes with one commit. Then one
    // commit for the block pair of the new directory (plus its erase) and one
    // for the entry in the parent, which also stores the attributes.
    let progs = device.progs() - before;
    let erases = device.erases.load(Ordering::SeqCst) - erases_before;
    assert_eq!(progs, 3);
    assert!(erases >= 1);

    let mut read = Attributes::new().set_mask(
        AttributeFlags::User
            | AttributeFlags::Group
            | AttributeFlags::Permissions
            | AttributeFlags::Kind
            | AttributeFlags::ModificationTime,
    );
    file_system::FileSystemOperations::get_attributes(&fs, path, &mut read).unwrap();
    assert_eq!(read.get_user(), Some(&UserIdentifier::new(7)));
    assert_eq!(read.get_group(), Some(&GroupIdentifier::new(8)));
    assert_eq!(read.get_kind(), Some(&Kind::Directory));
    assert_eq!(read.get_modification(), Some(&Time::new(5_000)));
}

#[test]
fn power_loss_during_create_never_leaves_wrong_attributes() {
    let path = Path::new("/file");

    // Total program operations a create needs on a freshly mounted device.
    let probe = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(probe);
    probe.reset_progs();
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();
    let total = probe.progs();
    assert_eq!(total, 2);
    std::mem::forget(fs);

    for allowed in 0..=total {
        let device = FaultDevice::new(DEVICE_SIZE);
        let fs = format_and_mount(device);
        device.reset_progs();
        device.fail_after(allowed);
        // The create may fail when the power loss hits inside it.
        let _ = file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes());
        // Simulate the power loss: no unmount, no further writes.
        std::mem::forget(fs);

        match classify_after_cut(device, path) {
            // The file does not exist.
            CutState::Absent => {}
            // The file exists with exactly the requested owner and permissions.
            CutState::Complete => {}
        }
    }
}

#[test]
fn torn_program_during_create_never_leaves_wrong_attributes() {
    let path = Path::new("/file");

    let probe = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(probe);
    probe.reset_progs();
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();
    let total = probe.progs();
    std::mem::forget(fs);

    // Fail the n-th program operation half-applied: LittleFS rejects the torn
    // commit on remount through its metadata CRC, so the outcome is the same
    // as a clean cut at that point.
    for torn in 1..=total {
        let device = FaultDevice::new(DEVICE_SIZE);
        let fs = format_and_mount(device);
        device.reset_progs();
        device.torn_at(torn);
        let _ = file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes());
        std::mem::forget(fs);

        match classify_after_cut(device, path) {
            CutState::Absent | CutState::Complete => {}
        }
    }
}

#[test]
fn power_loss_during_directory_create_never_leaves_wrong_attributes() {
    let path = Path::new("/directory");

    let attributes = || {
        Attributes::new()
            .set_user(UserIdentifier::new(7))
            .set_group(GroupIdentifier::new(8))
            .set_permissions(Permissions::DIRECTORY_DEFAULT)
            .set_modification(Time::new(5_000))
            .set_kind(Kind::Directory)
    };

    let probe = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(probe);
    probe.reset_progs();
    file_system::FileSystemOperations::create_directory(&fs, path, &attributes()).unwrap();
    let total = probe.progs();
    std::mem::forget(fs);

    for allowed in 0..=total {
        let device = FaultDevice::new(DEVICE_SIZE);
        let fs = format_and_mount(device);
        device.reset_progs();
        device.fail_after(allowed);
        let _ = file_system::FileSystemOperations::create_directory(&fs, path, &attributes());
        std::mem::forget(fs);

        device.allow_all();
        let fs = FileSystem::new(device, options()).unwrap();
        let mut read = Attributes::new().set_mask(owner_mask());
        match file_system::FileSystemOperations::get_attributes(&fs, path, &mut read) {
            Err(io_error::Kind::NotFound) => {}
            Ok(()) => {
                assert_eq!(read.get_user(), Some(&UserIdentifier::new(7)));
                assert_eq!(read.get_group(), Some(&GroupIdentifier::new(8)));
                assert_eq!(
                    read.get_permissions(),
                    Some(&Permissions::DIRECTORY_DEFAULT)
                );
            }
            Err(error) => panic!("unexpected error after power loss: {error:?}"),
        }
        std::mem::forget(fs);
    }
}

#[test]
fn failed_create_reports_the_state_of_the_volume() {
    let path = Path::new("/file");

    let probe = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(probe);
    probe.reset_progs();
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();
    let total = probe.progs();
    std::mem::forget(fs);

    // A transient I/O error (not a power loss) at any program operation of the
    // create: an error means that the path has no entry, and `Ok` means that
    // the entry is complete. No entry without attributes stays.
    for failure in 1..=total {
        let device = FaultDevice::new(DEVICE_SIZE);
        let fs = format_and_mount(device);
        device.reset_progs();
        device.fail_at(failure);
        let result =
            file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes());
        device.allow_all();
        match (result, read_owner(path, &fs)) {
            (Ok(()), Ok(attributes)) => {
                assert_eq!(attributes.get_user(), Some(&UserIdentifier::new(42)));
            }
            (Err(_), Err(io_error::Kind::NotFound)) => {}
            (result, read) => {
                panic!("create at program {failure}: {result:?}, but the entry reads {read:?}")
            }
        }
        std::mem::forget(fs);
    }
}

#[test]
fn failed_directory_create_reports_the_state_of_the_volume() {
    let path = Path::new("/directory");

    let attributes = || {
        Attributes::new()
            .set_user(UserIdentifier::new(7))
            .set_kind(Kind::Directory)
    };

    let probe = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(probe);
    probe.reset_progs();
    file_system::FileSystemOperations::create_directory(&fs, path, &attributes()).unwrap();
    let total = probe.progs();
    std::mem::forget(fs);

    for failure in 1..=total {
        let device = FaultDevice::new(DEVICE_SIZE);
        let fs = format_and_mount(device);
        device.reset_progs();
        device.fail_at(failure);
        let result = file_system::FileSystemOperations::create_directory(&fs, path, &attributes());
        device.allow_all();
        match (result, read_owner(path, &fs)) {
            (Ok(()), Ok(read)) => assert_eq!(read.get_user(), Some(&UserIdentifier::new(7))),
            (Err(_), Err(io_error::Kind::NotFound)) => {}
            (result, read) => {
                panic!("create at program {failure}: {result:?}, but the entry reads {read:?}")
            }
        }
        std::mem::forget(fs);
    }
}

#[test]
fn read_fault_during_create_never_removes_a_preexisting_entry() {
    // Scenario A: a pre-existing file with data. First measure how many reads
    // a create on the populated device performs (it fails with
    // AlreadyExists, but the reads are the fault points that matter).
    let probe = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(probe);
    let path = Path::new("/existing");
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        file.write(native, b"precious", 0)?;
        file.close(native)
    })
    .unwrap();
    probe.reset_reads();
    let result = file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes());
    assert_matches!(result, Err(io_error::Kind::AlreadyExists));
    let total_reads = probe.reads();
    assert!(total_reads > 0);
    std::mem::forget(fs);

    for fault in 1..=total_reads {
        let device = FaultDevice::new(DEVICE_SIZE);
        let fs = format_and_mount(device);
        file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();
        fs.operation(|native| {
            let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
            file.write(native, b"precious", 0)?;
            file.close(native)
        })
        .unwrap();
        device.reset_reads();
        device.fail_read_at(fault);
        // The create may fail, or may even report success: a failed read
        // poisons the LittleFS read cache, so a later lookup can miss the
        // existing entry and the exclusive create adds a duplicate name. What
        // must never happen is the old entry being removed.
        let _ = file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes());
        device.allow_all();
        // Remount with a fresh read cache before checking: the poisoned cache
        // of the faulted mount can hide the entry even though it is on disk.
        std::mem::forget(fs);
        let fs = FileSystem::new(device, options()).unwrap();
        // The pre-existing file is still there, with its owner and its data.
        let mut owner = Attributes::new().set_mask(owner_mask());
        file_system::FileSystemOperations::get_attributes(&fs, path, &mut owner)
            .unwrap_or_else(|e| panic!("fault {fault}: get_attributes -> {e:?}"));
        assert_eq!(owner.get_user(), Some(&UserIdentifier::new(42)));
        fs.operation(|native| {
            let mut file = File::lookup(native, path, AccessFlags::Read.into()).unwrap();
            let mut buffer = [0u8; 8];
            let read = file
                .read(native, &mut buffer, 0)
                .unwrap_or_else(|e| panic!("fault {fault}: read -> {e:?}"));
            assert_eq!(read, 8, "fault {fault}");
            assert_eq!(&buffer, b"precious");
            file.close(native)
        })
        .unwrap();
        std::mem::forget(fs);
    }

    // Scenario B: a pre-existing directory, same sweep.
    let probe = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(probe);
    let directory = Path::new("/existing-dir");
    file_system::FileSystemOperations::create_directory(
        &fs,
        directory,
        &Attributes::new()
            .set_user(UserIdentifier::new(7))
            .set_kind(Kind::Directory),
    )
    .unwrap();
    probe.reset_reads();
    let result = file_system::FileSystemOperations::create_directory(
        &fs,
        directory,
        &Attributes::new().set_kind(Kind::Directory),
    );
    assert_matches!(result, Err(io_error::Kind::AlreadyExists));
    let total_reads = probe.reads();
    assert!(total_reads > 0);
    std::mem::forget(fs);

    for fault in 1..=total_reads {
        let device = FaultDevice::new(DEVICE_SIZE);
        let fs = format_and_mount(device);
        file_system::FileSystemOperations::create_directory(
            &fs,
            directory,
            &Attributes::new()
                .set_user(UserIdentifier::new(7))
                .set_kind(Kind::Directory),
        )
        .unwrap();
        device.reset_reads();
        device.fail_read_at(fault);
        // Same as for files: the mkdir may fail or report success through a
        // poisoned read cache, but the pre-existing directory must survive.
        let _ = file_system::FileSystemOperations::create_directory(
            &fs,
            directory,
            &Attributes::new().set_kind(Kind::Directory),
        );
        device.allow_all();
        // Remount with a fresh read cache before checking.
        std::mem::forget(fs);
        let fs = FileSystem::new(device, options()).unwrap();
        let mut owner = Attributes::new().set_mask(owner_mask());
        file_system::FileSystemOperations::get_attributes(&fs, directory, &mut owner)
            .unwrap_or_else(|e| panic!("fault {fault}: get_attributes -> {e:?}"));
        assert_eq!(owner.get_user(), Some(&UserIdentifier::new(7)));
        std::mem::forget(fs);
    }
}

#[test]
fn size_change_is_committed_at_once_and_visible_immediately() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/file");
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        file.write(native, b"0123456789", 0)?;
        file.close(native)
    })
    .unwrap();

    // A size change is committed at the call, not deferred to close: a path
    // stat and a freshly opened handle see the new size right away.
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        file.set_attributes(native, &Attributes::new().set_size(3))?;
        assert_eq!(device.progs(), 1, "size change commits at once");
        file.close(native)
    })
    .unwrap();
    assert_eq!(
        device.progs(),
        1,
        "close after a committed size change adds nothing"
    );

    let mut size = Attributes::new().set_mask(AttributeFlags::Size);
    file_system::FileSystemOperations::get_attributes(&fs, path, &mut size).unwrap();
    assert_eq!(size.get_size(), Some(&3));
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::Read.into()).unwrap();
        let mut buffer = [0u8; 16];
        assert_eq!(file.read(native, &mut buffer, 0).unwrap(), 3);
        file.close(native)
    })
    .unwrap();
}

#[test]
fn permission_change_with_pending_write_commits_at_once() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/file");
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();

    // A handle-level chmod with a pending write is committed at the call, so
    // path checks by other openers see the new permissions immediately.
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        assert_eq!(file.write(native, b"x", 0)?, 1);
        assert_eq!(device.progs(), 0, "the write itself is still pending");
        file.set_attributes(
            native,
            &Attributes::new().set_permissions(Permissions::ALL_READ_WRITE),
        )?;
        assert_eq!(
            device.progs(),
            1,
            "the chmod commits data and metadata at once"
        );
        file.close(native)
    })
    .unwrap();
    assert_eq!(
        device.progs(),
        1,
        "close adds nothing after the chmod commit"
    );
    let attributes = read_owner(path, &fs).unwrap();
    assert_eq!(
        attributes.get_permissions(),
        Some(&Permissions::ALL_READ_WRITE)
    );
}

#[test]
fn time_change_with_pending_write_still_defers_to_close() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let fs = format_and_mount(device);
    let path = Path::new("/file");
    file_system::FileSystemOperations::create_file(&fs, path, &creation_attributes()).unwrap();

    // Time-only changes keep riding along with pending data: 20 writes with a
    // time update after each, then close, cost exactly one commit.
    device.reset_progs();
    fs.operation(|native| {
        let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into()).unwrap();
        for index in 0..20u64 {
            assert_eq!(file.write(native, b"x", index)?, 1);
            file.set_attributes(
                native,
                &Attributes::new()
                    .set_modification(Time::new(10_000 + index))
                    .set_status(Time::new(10_000 + index)),
            )?;
        }
        file.close(native)
    })
    .unwrap();
    assert_eq!(device.progs(), 1);
}

#[test]
fn open_file_context_size_is_stable() {
    // The attribute buffer lives in the open file context for as long as the
    // file is open. Assert its size so growth is caught by the tests: 160
    // bytes on 32-bit targets, 200 bytes on 64-bit hosts.
    let expected = if core::mem::size_of::<usize>() == 4 {
        160
    } else {
        200
    };
    assert_eq!(core::mem::size_of::<File>(), expected);
    assert_eq!(
        core::mem::size_of::<crate::attributes::InternalAttributes>(),
        48
    );
}

// ---------------------------------------------------------------------------
// Randomised read-fault sweep: random trees with churn, one read-error window
// injected at every read of a create over an existing entry. The cleanup of a
// failed create must never remove or alter a pre-existing entry. The fixed
// seed set includes the seeds that reproduced removals before the read cache
// was emptied before the cleanup probe.
// ---------------------------------------------------------------------------
mod randomised_sweep {
    use super::*;
    use crate::Directory;
    use alloc::string::{String, ToString};
    use alloc::vec::Vec;
    use file_system::FileSystemOperations;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    fn sweep_attributes(uid: u16) -> Attributes {
        Attributes::new()
            .set_user(UserIdentifier::new(uid))
            .set_group(GroupIdentifier::new(43))
            .set_permissions(Permissions::USER_READ_WRITE)
            .set_kind(Kind::File)
    }

    fn sweep_dir_attributes(uid: u16) -> Attributes {
        Attributes::new()
            .set_user(UserIdentifier::new(uid))
            .set_kind(Kind::Directory)
    }

    fn put(fs: &FileSystem, path: &str, data: &[u8]) {
        FileSystemOperations::create_file(fs, Path::new(path), &sweep_attributes(42)).unwrap();
        if !data.is_empty() {
            fs.operation(|native| {
                let mut file =
                    File::lookup(native, Path::new(path), AccessFlags::READ_WRITE.into())?;
                file.write(native, data, 0)?;
                file.close(native)
            })
            .unwrap();
        }
    }

    fn mkdir(fs: &FileSystem, path: &str) {
        FileSystemOperations::create_directory(fs, Path::new(path), &sweep_dir_attributes(7))
            .unwrap();
    }

    /// Build a random tree with random churn; return the directories and files.
    fn random_layout(fs: &FileSystem, seed: u64) -> (Vec<String>, Vec<String>) {
        let mut rng = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
        let mut dirs: Vec<String> = alloc::vec!["/".to_string()];
        let mut files: Vec<String> = Vec::new();
        let mut counter = 0;
        let steps = 8 + rng.below(40);
        for _ in 0..steps {
            let parent = dirs[rng.below(dirs.len() as u64) as usize].clone();
            let name = alloc::format!("n{counter}");
            counter += 1;
            let path = if parent == "/" {
                alloc::format!("/{name}")
            } else {
                alloc::format!("{parent}/{name}")
            };
            match rng.below(10) {
                0..=3 => {
                    let size = match rng.below(4) {
                        0 => 0,
                        1 => rng.below(40),
                        2 => rng.below(300),
                        _ => rng.below(1500),
                    } as usize;
                    let data: Vec<u8> = (0..size).map(|i| (i as u64 ^ rng.next()) as u8).collect();
                    put(fs, &path, &data);
                    files.push(path);
                }
                4..=5 => {
                    if dirs.len() < 6 {
                        mkdir(fs, &path);
                        dirs.push(path);
                    }
                }
                6 => {
                    if !files.is_empty() {
                        let file = files[rng.below(files.len() as u64) as usize].clone();
                        let _ = FileSystemOperations::set_attributes(
                            fs,
                            Path::new(&file),
                            &Attributes::new().set_permissions(Permissions::ALL_READ_WRITE),
                        );
                    }
                }
                7 => {
                    if files.len() > 2 {
                        let index = rng.below(files.len() as u64) as usize;
                        let file = files.remove(index);
                        FileSystemOperations::remove(fs, Path::new(&file)).unwrap();
                    }
                }
                8 => {
                    if !files.is_empty() {
                        let file = files[rng.below(files.len() as u64) as usize].clone();
                        let extra = alloc::vec![7u8; rng.below(600) as usize + 1];
                        fs.operation(|native| {
                            let mut handle = File::lookup(
                                native,
                                Path::new(&file),
                                AccessFlags::READ_WRITE.into(),
                            )?;
                            handle.write(native, &extra, 0)?;
                            handle.close(native)
                        })
                        .unwrap();
                    }
                }
                _ => {
                    // Directory churn: add and remove a temporary file to force
                    // commits and metadata-pair compaction.
                    let temporary = alloc::format!(
                        "{}/tmp{counter}",
                        if parent == "/" { "" } else { parent.as_str() }
                    );
                    put(fs, &temporary, b"t");
                    FileSystemOperations::remove(fs, Path::new(&temporary)).unwrap();
                }
            }
        }
        (dirs, files)
    }

    fn walk(fs: &FileSystem, directory: &str, out: &mut Vec<String>) {
        let names: Vec<(String, Kind, u64)> = fs
            .operation(|native| {
                let mut dir = Directory::lookup(native, Path::new(directory))?;
                let mut entries = Vec::new();
                while let Some(entry) = dir.read(native)? {
                    if entry.name == "." || entry.name == ".." {
                        continue;
                    }
                    entries.push((entry.name.clone(), entry.kind, entry.size));
                }
                dir.close(native)?;
                Ok(entries)
            })
            .unwrap_or_else(|error| panic!("walk {directory}: {error:?}"));
        let mut names = names;
        names.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, kind, size) in names {
            let path = if directory == "/" {
                alloc::format!("/{name}")
            } else {
                alloc::format!("{directory}/{name}")
            };
            let mut owner = Attributes::new().set_mask(owner_mask());
            let attributes =
                match FileSystemOperations::get_attributes(fs, Path::new(&path), &mut owner) {
                    Ok(()) => {
                        alloc::format!("{:?}/{:?}", owner.get_user(), owner.get_permissions())
                    }
                    Err(error) => alloc::format!("ERR {error:?}"),
                };
            let content = if kind == Kind::File {
                fs.operation(|native| {
                    let mut file =
                        File::lookup(native, Path::new(&path), AccessFlags::Read.into())?;
                    let mut buffer = alloc::vec![0u8; 4096];
                    let count = file.read(native, &mut buffer, 0)?;
                    file.close(native)?;
                    let sum: u64 = buffer[..count].iter().map(|byte| *byte as u64).sum();
                    Ok(alloc::format!("{count}:{sum}"))
                })
                .unwrap_or_else(|error| alloc::format!("READERR {error:?}"))
            } else {
                String::new()
            };
            out.push(alloc::format!(
                "{path} {kind:?} size={size} attrs={attributes} content={content}"
            ));
            if kind == Kind::Directory {
                walk(fs, &path, out);
            }
        }
    }

    /// Remount with an empty read cache and snapshot the whole tree.
    fn snapshot(device: &'static FaultDevice, cache: usize) -> Vec<String> {
        device.allow_all();
        let fs = FileSystem::new(device, Options::new(cache)).unwrap();
        let mut out = Vec::new();
        walk(&fs, "/", &mut out);
        std::mem::forget(fs);
        out
    }

    #[derive(Clone, Copy, Debug)]
    enum Target {
        File,
        Directory,
    }

    fn build(
        seed: u64,
        cache: usize,
        remount: bool,
    ) -> (&'static FaultDevice, FileSystem, Vec<String>, Vec<String>) {
        let device = FaultDevice::new(DEVICE_SIZE);
        FileSystem::format(device, Options::new(cache)).unwrap();
        let fs = FileSystem::new(device, Options::new(cache)).unwrap();
        let (dirs, files) = random_layout(&fs, seed);
        let fs = if remount {
            std::mem::forget(fs);
            FileSystem::new(device, Options::new(cache)).unwrap()
        } else {
            fs
        };
        (device, fs, dirs, files)
    }

    #[test]
    fn randomised_read_fault_sweep_never_removes_a_preexisting_entry() {
        // Fixed seed set (fast enough for CI) including the seeds that removed
        // a pre-existing entry before the read cache was emptied before the
        // cleanup probe.
        const SEEDS: [u64; 3] = [18, 28, 40];
        let mut faulted_creates = 0usize;
        for seed in SEEDS {
            let cache = [128usize, 256, 512][(seed % 3) as usize];
            for remount in [false, true] {
                let (_probe_device, probe_fs, dirs, files) = build(seed, cache, remount);
                let mut rng = Rng(seed * 7 + 3);
                let mut targets: Vec<(String, Target)> = Vec::new();
                for _ in 0..3 {
                    if !files.is_empty() {
                        let file = files[rng.below(files.len() as u64) as usize].clone();
                        targets.push((file.clone(), Target::File));
                        targets.push((file, Target::Directory));
                    }
                    let directory = dirs[rng.below(dirs.len() as u64) as usize].clone();
                    if directory != "/" {
                        targets.push((directory.clone(), Target::Directory));
                        targets.push((directory, Target::File));
                    }
                }
                std::mem::forget(probe_fs);

                for (target, kind) in targets {
                    let create = |fs: &FileSystem| match kind {
                        Target::File => FileSystemOperations::create_file(
                            fs,
                            Path::new(&target),
                            &sweep_attributes(99),
                        ),
                        Target::Directory => FileSystemOperations::create_directory(
                            fs,
                            Path::new(&target),
                            &sweep_dir_attributes(99),
                        ),
                    };
                    // Probe: how many reads does a create over the existing
                    // entry perform?
                    let (probe_device, probe_fs, _, _) = build(seed, cache, remount);
                    probe_device.reset_reads();
                    let result = create(&probe_fs);
                    assert!(
                        result.is_err(),
                        "seed {seed}: create over existing must fail"
                    );
                    let total = probe_device.reads();
                    std::mem::forget(probe_fs);
                    // Reference tree from a fresh device.
                    let (reference_device, reference_fs, _, _) = build(seed, cache, remount);
                    std::mem::forget(reference_fs);
                    let reference = snapshot(reference_device, cache);

                    for window in [1usize, 2] {
                        for fault in 1..=total {
                            let (device, fs, _, _) = build(seed, cache, remount);
                            device.reset_reads();
                            device.reset_progs();
                            device.fail_read_window(fault, window);
                            let _ = create(&fs);
                            faulted_creates += 1;
                            std::mem::forget(fs);
                            let after = snapshot(device, cache);
                            for line in &reference {
                                if !after.contains(line) {
                                    std::println!(
                                        "seed {seed} cache {cache} remount {remount} target {target} {kind:?} window {window} fault {fault}/{total}: entry removed or changed: {line}"
                                    );
                                    std::println!("REFERENCE ({}):", reference.len());
                                    for l in &reference {
                                        std::println!("  R {l}");
                                    }
                                    std::println!("AFTER ({}):", after.len());
                                    for l in &after {
                                        std::println!("  A {l}");
                                    }
                                    panic!("entry removed or changed");
                                }
                            }
                        }
                    }
                }
            }
        }
        std::println!(
            "randomised sweep: {faulted_creates} faulted creates over existing entries, no pre-existing entry removed"
        );
    }

    /// An entry without any Xila attribute but with data, as an image built by
    /// a host tool would contain.
    fn layout_legacy_with_data(fs: &FileSystem) {
        fs.operation(|native| {
            let mut file = crate::littlefs::lfs_file_t::default();
            let path = alloc::ffi::CString::new("/legacy").unwrap();
            let opened = unsafe {
                crate::littlefs::lfs_file_open(
                    native,
                    &mut file,
                    path.as_ptr(),
                    crate::constants::OPEN_READ_WRITE | crate::constants::OPEN_CREATE,
                )
            };
            assert_eq!(opened, 0);
            let data = b"legacy-precious-data";
            let written = unsafe {
                crate::littlefs::lfs_file_write(
                    native,
                    &mut file,
                    data.as_ptr() as *const _,
                    data.len() as u32,
                )
            };
            assert_eq!(written, data.len() as i32);
            let closed = unsafe { crate::littlefs::lfs_file_close(native, &mut file) };
            assert_eq!(closed, 0);
            Ok(())
        })
        .unwrap();
    }

    fn build_legacy(
        cache: usize,
        remount: bool,
    ) -> (&'static FaultDevice, FileSystem, Vec<String>, Vec<String>) {
        let device = FaultDevice::new(DEVICE_SIZE);
        FileSystem::format(device, Options::new(cache)).unwrap();
        let fs = FileSystem::new(device, Options::new(cache)).unwrap();
        layout_legacy_with_data(&fs);
        let fs = if remount {
            std::mem::forget(fs);
            FileSystem::new(device, Options::new(cache)).unwrap()
        } else {
            fs
        };
        (
            device,
            fs,
            alloc::vec![],
            alloc::vec!["/legacy".to_string()],
        )
    }

    #[test]
    fn legacy_attribute_less_file_with_data_survives_read_faults() {
        // A create over a legacy attribute-less file must never remove it: the
        // pre-create lookup answers AlreadyExists for it. One window-1 read
        // fault during the create deleted it at every sweep before that.
        let mut faulted_creates = 0usize;
        for cache in [128usize, 256, 512] {
            for remount in [false, true] {
                for window in [1usize, 2] {
                    // Probe: reads a create over the existing entry performs.
                    let (probe_device, probe_fs, _, _) = build_legacy(cache, remount);
                    probe_device.reset_reads();
                    let result = FileSystemOperations::create_file(
                        &probe_fs,
                        Path::new("/legacy"),
                        &sweep_attributes(99),
                    );
                    assert_matches!(result, Err(io_error::Kind::AlreadyExists));
                    let total = probe_device.reads();
                    std::mem::forget(probe_fs);
                    // Reference tree from a fresh device.
                    let (reference_device, reference_fs, _, _) = build_legacy(cache, remount);
                    std::mem::forget(reference_fs);
                    let reference = snapshot(reference_device, cache);

                    for fault in 1..=total {
                        let (device, fs, _, _) = build_legacy(cache, remount);
                        device.reset_reads();
                        device.reset_progs();
                        device.fail_read_window(fault, window);
                        let _ = FileSystemOperations::create_file(
                            &fs,
                            Path::new("/legacy"),
                            &sweep_attributes(99),
                        );
                        faulted_creates += 1;
                        std::mem::forget(fs);
                        let after = snapshot(device, cache);
                        for line in &reference {
                            assert!(
                                after.contains(line),
                                "legacy cache {cache} remount {remount} window {window} fault {fault}/{total}: entry removed or changed: {line}"
                            );
                        }
                    }
                }
            }
        }
        std::println!(
            "legacy sweep: {faulted_creates} faulted creates over the legacy file, it survived every fault point"
        );
    }

    /// Pick the sweep targets for a seed, as two random file and directory pairs.
    fn pick_targets(seed: u64, dirs: &[String], files: &[String]) -> Vec<(String, Target)> {
        let mut rng = Rng(seed * 7 + 3);
        let mut targets: Vec<(String, Target)> = Vec::new();
        for _ in 0..2 {
            if !files.is_empty() {
                let file = files[rng.below(files.len() as u64) as usize].clone();
                targets.push((file.clone(), Target::File));
                targets.push((file, Target::Directory));
            }
            let directory = dirs[rng.below(dirs.len() as u64) as usize].clone();
            if directory != "/" {
                targets.push((directory.clone(), Target::Directory));
                targets.push((directory, Target::File));
            }
        }
        targets
    }

    fn create_over(
        target: &str,
        kind: Target,
    ) -> impl Fn(&FileSystem) -> io_error::Result<()> + '_ {
        move |fs| match kind {
            Target::File => {
                FileSystemOperations::create_file(fs, Path::new(target), &sweep_attributes(99))
            }
            Target::Directory => FileSystemOperations::create_directory(
                fs,
                Path::new(target),
                &sweep_dir_attributes(99),
            ),
        }
    }

    /// After a faulted create without a remount, the live mount must show the
    /// same tree as a clean mount. Fails without the operation-level cache
    /// drop, where the stale read cache serves wrong bytes after the failed
    /// read.
    #[test]
    fn live_state_after_faulted_create_matches_reference() {
        const SEEDS: [u64; 3] = [1, 2, 3];
        let mut cases = 0usize;
        let mut mismatches = 0usize;
        for seed in SEEDS {
            let cache = [128usize, 256, 512][(seed % 3) as usize];
            let (_d, fs0, dirs, files) = build(seed, cache, true);
            std::mem::forget(fs0);
            for (target, kind) in pick_targets(seed, &dirs, &files) {
                let create = create_over(&target, kind);
                let (probe_device, probe_fs, _, _) = build(seed, cache, true);
                probe_device.reset_reads();
                let _ = create(&probe_fs);
                let total = probe_device.reads();
                std::mem::forget(probe_fs);
                let (reference_device, reference_fs, _, _) = build(seed, cache, true);
                std::mem::forget(reference_fs);
                let reference = snapshot(reference_device, cache);

                for window in [1usize, 2] {
                    for fault in 1..=total {
                        let (device, fs, _, _) = build(seed, cache, true);
                        device.reset_reads();
                        device.fail_read_window(fault, window);
                        let _ = create(&fs);
                        device.allow_all();
                        let mut live = Vec::new();
                        let walked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            walk(&fs, "/", &mut live)
                        }));
                        cases += 1;
                        if walked.is_err() {
                            live.clear();
                            live.push(String::from("WALK ERROR"));
                        }
                        if live != reference {
                            mismatches += 1;
                            if mismatches <= 5 {
                                std::println!(
                                    "LIVE MISMATCH seed {seed} cache {cache} target {target} {kind:?} window {window} fault {fault}/{total}"
                                );
                                for line in &reference {
                                    if !live.contains(line) {
                                        std::println!("   LIVE MISSING/CHANGED: {line}");
                                    }
                                }
                                for line in &live {
                                    if !reference.contains(line) {
                                        std::println!("   LIVE NEW: {line}");
                                    }
                                }
                            }
                        }
                        std::mem::forget(fs);
                    }
                }
            }
        }
        std::println!("live sweep: {cases} faulted creates, {mismatches} live-mount mismatches");
        assert_eq!(mismatches, 0);
    }

    /// After a faulted create without a remount, further writes on the same
    /// mount must not damage the volume: a clean remount shows the reference
    /// tree plus exactly the new entries. Fails without the operation-level
    /// cache drop, where the stale read cache corrupts unrelated entries.
    #[test]
    fn write_after_faulted_create_does_not_damage_the_volume() {
        const SEEDS: [u64; 3] = [1, 2, 3];
        let mut cases = 0usize;
        let mut damaged = 0usize;
        for seed in SEEDS {
            let cache = [128usize, 256, 512][(seed % 3) as usize];
            let (_d, fs0, dirs, files) = build(seed, cache, true);
            std::mem::forget(fs0);
            for (target, kind) in pick_targets(seed, &dirs, &files) {
                let create = create_over(&target, kind);
                let (probe_device, probe_fs, _, _) = build(seed, cache, true);
                probe_device.reset_reads();
                let _ = create(&probe_fs);
                let total = probe_device.reads();
                std::mem::forget(probe_fs);
                let (reference_device, reference_fs, _, _) = build(seed, cache, true);
                std::mem::forget(reference_fs);
                let reference = snapshot(reference_device, cache);

                for window in [1usize, 2] {
                    for fault in 1..=total {
                        let (device, fs, _, _) = build(seed, cache, true);
                        device.reset_reads();
                        device.fail_read_window(fault, window);
                        let _ = create(&fs);
                        device.allow_all();
                        // Write more on the same mount, without a remount.
                        let mut follow_up_errors = 0usize;
                        for index in 0..6 {
                            let name = alloc::format!("/zz{index}");
                            if FileSystemOperations::create_file(
                                &fs,
                                Path::new(&name),
                                &sweep_attributes(5),
                            )
                            .is_err()
                            {
                                follow_up_errors += 1;
                            }
                        }
                        cases += 1;
                        std::mem::forget(fs);
                        device.allow_all();
                        let after = snapshot(device, cache);
                        let bad = !reference.iter().all(|line| after.contains(line))
                            || after.len() != reference.len() + 6 - follow_up_errors;
                        if bad {
                            damaged += 1;
                            if damaged <= 3 {
                                std::println!(
                                    "DAMAGED seed {seed} cache {cache} target {target} {kind:?} window {window} fault {fault}/{total} follow-up-errors {follow_up_errors}"
                                );
                                for line in &reference {
                                    if !after.contains(line) {
                                        std::println!("   MISSING/CHANGED: {line}");
                                    }
                                }
                                for line in &after {
                                    if !reference.contains(line) {
                                        std::println!("   NEW: {line}");
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        std::println!("write-after sweep: {cases} faulted creates, {damaged} damaged volumes");
        assert_eq!(damaged, 0);
    }

    /// A failed device read leaves the key of the failed block in a read cache
    /// with stale bytes. These tests check, for every kind of operation that
    /// can fail, that nothing later reads from those bytes. The oracle is a
    /// fresh mount of the same device: the live mount must show the same tree,
    /// and a write on the live mount must give the same results and the same
    /// tree as on a fresh mount.
    mod stale_read_cache {
        use super::*;
        use file_system::{
            BaseOperations, Context, DirectSynchronousOperations, DirectoryOperations,
            SynchronousOperations,
        };

        fn dump(device: &'static FaultDevice) -> Vec<u8> {
            let mut image = alloc::vec![0u8; DEVICE_SIZE];
            DirectSynchronousOperations::read_sync(&device.inner, &mut image, 0).unwrap();
            image
        }

        fn restore(image: &[u8]) -> &'static FaultDevice {
            let device = FaultDevice::new(DEVICE_SIZE);
            DirectSynchronousOperations::write_sync(&device.inner, image, 0).unwrap();
            device
        }

        fn rename_fixture() -> (&'static FaultDevice, FileSystem) {
            let device = FaultDevice::new(DEVICE_SIZE);
            let fs = format_and_mount(device);
            mkdir(&fs, "/directory");
            put(&fs, "/source", &[0x42; 700]);
            put(&fs, "/untouched", b"keep");
            drop(fs);
            (device, FileSystem::new(device, options()).unwrap())
        }

        fn rename_source(fs: &FileSystem) -> Result<()> {
            fs.rename(Path::new("/source"), Path::new("/directory/destination"))
        }

        #[test]
        fn create_after_failed_rename_preserves_the_file() {
            let (device, fs) = rename_fixture();
            let image = dump(device);
            device.reset_reads();
            device.reset_progs();
            rename_source(&fs).unwrap();
            let programs = device.progs();
            let reads = device.reads();
            assert!(reads > 0 && programs >= 2);

            let fault_types = [
                (
                    "read",
                    reads,
                    FaultDevice::fail_read_at as fn(&FaultDevice, usize),
                ),
                ("program", programs, FaultDevice::fail_at),
            ];
            for (operation, count, inject) in fault_types {
                let mut failures = 0;
                for fault in 1..=count {
                    let device = restore(&image);
                    let fs = FileSystem::new(device, options()).unwrap();
                    device.reset_reads();
                    device.reset_progs();
                    inject(device, fault);
                    let result = rename_source(&fs);
                    device.allow_all();
                    if result.is_ok() {
                        continue;
                    }
                    assert_eq!(result, Err(io_error::Kind::InputOutput));
                    failures += 1;

                    let reference_device = restore(&dump(device));
                    let reference = FileSystem::new(reference_device, options()).unwrap();
                    let follow_up = |fs: &FileSystem| {
                        fs.create_file(Path::new("/created"), &sweep_attributes(7))
                    };
                    follow_up(&fs).unwrap();
                    follow_up(&reference).unwrap();
                    drop(reference);

                    let mut live = Vec::new();
                    walk(&fs, "/", &mut live);
                    drop(fs);
                    let fresh = snapshot(device, CACHE_SIZE);
                    let expected = snapshot(reference_device, CACHE_SIZE);
                    assert_eq!(live, fresh, "{operation} fault {fault}/{count}");
                    assert_eq!(fresh, expected, "{operation} fault {fault}/{count}");

                    let mut moved = live.iter().filter(|entry| {
                        entry.starts_with("/source ")
                            || entry.starts_with("/directory/destination ")
                    });
                    assert!(
                        moved
                            .next()
                            .is_some_and(|entry| entry.ends_with("content=700:46200"))
                            && moved.next().is_none(),
                        "{operation} fault {fault}/{count}: {live:?}"
                    );
                }
                assert!(failures > 0, "{operation}");
            }
        }

        #[test]
        fn failed_rename_recovery_moves_open_handles_and_retries_mount() {
            let (device, fs) = rename_fixture();
            let mut directory = Context::new_empty();
            let mut file = Context::new_empty();
            fs.lookup_directory(&mut directory, Path::new("/")).unwrap();
            fs.lookup_file(
                &mut file,
                Path::new("/untouched"),
                AccessFlags::READ_WRITE.into(),
            )
            .unwrap();
            SynchronousOperations::write_sync(&fs, &mut file, b"uncommitted", 0).unwrap();

            device.reset_progs();
            device.fail_at(1);
            assert_eq!(rename_source(&fs), Err(io_error::Kind::InputOutput));
            device.allow_all();
            device.reset_progs();

            // The new mount fails: the old one stays, and nothing is written.
            let create = || fs.create_file(Path::new("/created"), &sweep_attributes(7));
            device.reset_reads();
            device.fail_read_at(1);
            assert_eq!(create(), Err(io_error::Kind::InputOutput));
            assert_eq!(device.progs(), 0);
            device.allow_all();

            // The next operation replaces the mount with the handles open.
            create().unwrap();
            // The directory does not list any more. A path below it works.
            assert_eq!(
                DirectoryOperations::read(&fs, &mut directory).map(|_| ()),
                Err(io_error::Kind::InputOutput)
            );
            // The data of the writer did not reach the volume: it never gets
            // a success.
            assert_eq!(
                SynchronousOperations::write_sync(&fs, &mut file, b"more", 0),
                Err(io_error::Kind::InputOutput)
            );
            assert_eq!(
                SynchronousOperations::flush_sync(&fs, &mut file),
                Err(io_error::Kind::InputOutput)
            );
            assert_eq!(
                BaseOperations::close(&fs, &mut file),
                Err(io_error::Kind::InputOutput)
            );
            DirectoryOperations::close(&fs, &mut directory).unwrap();

            let mut tree = Vec::new();
            walk(&fs, "/", &mut tree);
            assert!(
                tree.iter().any(|entry| {
                    entry.starts_with("/untouched ") && entry.ends_with("content=4:421")
                }),
                "{tree:?}"
            );
            assert_eq!(tree, snapshot(device, CACHE_SIZE));
        }

        /// Writes that read the metadata of the volume: a directory creation, a
        /// write to an existing file and the removal of that file.
        fn follow_up(fs: &FileSystem, existing: &str) -> Vec<String> {
            let mut results = Vec::new();
            results.push(alloc::format!(
                "{:?}",
                FileSystemOperations::create_directory(
                    fs,
                    Path::new("/zzd"),
                    &sweep_dir_attributes(5)
                )
            ));
            results.push(alloc::format!(
                "{:?}",
                fs.operation(|native| {
                    let mut file =
                        File::lookup(native, Path::new(existing), AccessFlags::READ_WRITE.into())?;
                    file.write(native, &[0x5a; 40], 0)?;
                    file.close(native)
                })
            ));
            results.push(alloc::format!(
                "{:?}",
                FileSystemOperations::remove(fs, Path::new(existing))
            ));
            results
        }

        /// Run `operation` with a read error window at every read it performs.
        fn sweep(name: &str, operation: impl Fn(&FileSystem, &[String], &[String])) {
            let mut cases = 0usize;
            let mut mismatches = 0usize;
            // Seeds 1 and 2 already fail without the operation-level cache
            // drop; seed 3 is trimmed to keep the debug run fast.
            for seed in [1u64, 2] {
                let cache = [128usize, 256, 512][(seed % 3) as usize];
                let (device, fs, dirs, files) = build(seed, cache, true);
                device.reset_reads();
                operation(&fs, &dirs, &files);
                let total = device.reads();
                std::mem::forget(fs);
                for window in [1usize, 2] {
                    for fault in 1..=total {
                        // The live mount shows the tree of the device.
                        let (device, fs, dirs, files) = build(seed, cache, true);
                        device.reset_reads();
                        device.fail_read_window(fault, window);
                        operation(&fs, &dirs, &files);
                        device.allow_all();
                        let mut live = Vec::new();
                        walk(&fs, "/", &mut live);
                        let fresh = snapshot(device, cache);
                        std::mem::forget(fs);
                        cases += 1;
                        if live != fresh {
                            mismatches += 1;
                            std::println!(
                                "{name}: LIVE MISMATCH seed {seed} window {window} fault {fault}/{total}"
                            );
                        }

                        // A write on the live mount behaves as on a fresh mount.
                        let (device, fs, dirs, files) = build(seed, cache, true);
                        device.reset_reads();
                        device.fail_read_window(fault, window);
                        operation(&fs, &dirs, &files);
                        device.allow_all();
                        let image = dump(device);
                        let live_results = follow_up(&fs, &files[0]);
                        std::mem::forget(fs);
                        let live_after = snapshot(device, cache);
                        let reference_device = restore(&image);
                        let reference_fs =
                            FileSystem::new(reference_device, Options::new(cache)).unwrap();
                        let reference_results = follow_up(&reference_fs, &files[0]);
                        std::mem::forget(reference_fs);
                        let reference_after = snapshot(reference_device, cache);
                        cases += 1;
                        if live_results != reference_results || live_after != reference_after {
                            mismatches += 1;
                            std::println!(
                                "{name}: WRITE MISMATCH seed {seed} window {window} fault {fault}/{total}"
                            );
                        }
                    }
                }
            }
            std::println!("{name}: {cases} checks, {mismatches} mismatches");
            assert_eq!(mismatches, 0, "{name}");
        }

        /// Operations that fail with an I/O error through the two entry points
        /// of the file system: `operation` (path operations) and
        /// `operation_with_context` (operations on an open handle).
        #[test]
        fn failed_operations_leave_no_stale_read_cache() {
            sweep("stat", |fs, _, files| {
                let mut attributes = Attributes::new().set_mask(owner_mask());
                let _ =
                    FileSystemOperations::get_attributes(fs, Path::new(&files[0]), &mut attributes);
            });
            sweep("remove", |fs, _, files| {
                let _ = FileSystemOperations::remove(fs, Path::new(&files[0]));
            });
            sweep("directory read through a handle", |fs, _, _| {
                let mut context = Context::new_empty();
                if FileSystemOperations::lookup_directory(fs, &mut context, Path::new("/")).is_ok()
                {
                    while let Ok(Some(_)) = DirectoryOperations::read(fs, &mut context) {}
                    let _ = DirectoryOperations::close(fs, &mut context);
                }
            });
            sweep("write through a handle", |fs, _, files| {
                let mut context = Context::new_empty();
                if FileSystemOperations::lookup_file(
                    fs,
                    &mut context,
                    Path::new(&files[0]),
                    AccessFlags::READ_WRITE.into(),
                )
                .is_ok()
                {
                    let _ = SynchronousOperations::write_sync(fs, &mut context, &[0x33; 40], 0);
                    let _ = BaseOperations::close(fs, &mut context);
                }
            });
        }

        /// A create fails with NotFound (the parent does not exist), so the
        /// error is not an I/O error. The cleanup probe of the create can
        /// still hit a read error and ignore it.
        #[test]
        fn failed_create_with_another_error_leaves_no_stale_read_cache() {
            sweep("create in a missing directory", |fs, _, _| {
                let _ = FileSystemOperations::create_file(
                    fs,
                    Path::new("/missing_parent/x"),
                    &sweep_attributes(99),
                );
            });
        }

        fn read_at(
            fs: &FileSystem,
            context: &mut Context,
            offset: u64,
            length: usize,
        ) -> Result<Vec<u8>> {
            let mut buffer = alloc::vec![0u8; length];
            let count = SynchronousOperations::read_sync(fs, context, &mut buffer, offset)?;
            buffer.truncate(count);
            Ok(buffer)
        }

        /// LittleFS reads the data of a file through the cache of the file. A
        /// failed read must not make the retried read on the same handle
        /// return stale bytes.
        #[test]
        fn failed_read_can_be_retried_on_the_same_handle() {
            let mut checks = 0usize;
            let mut wrong = 0usize;
            for seed in [1u64, 2, 3, 4, 5, 6] {
                let cache = [128usize, 256, 512][(seed % 3) as usize];
                let (device, fs, _, files) = build(seed, cache, true);
                let image = dump(device);
                std::mem::forget(fs);
                for path in files.iter().take(4) {
                    for (offset, length) in [(0u64, 4096usize), (0, 16), (100, 16)] {
                        let device = restore(&image);
                        let fs = FileSystem::new(device, Options::new(cache)).unwrap();
                        let mut context = Context::new_empty();
                        device.reset_reads();
                        FileSystemOperations::lookup_file(
                            &fs,
                            &mut context,
                            Path::new(path),
                            AccessFlags::Read.into(),
                        )
                        .unwrap();
                        let expected = read_at(&fs, &mut context, offset, length).unwrap();
                        let total = device.reads();
                        BaseOperations::close(&fs, &mut context).unwrap();
                        std::mem::forget(fs);
                        if expected.is_empty() {
                            continue;
                        }
                        for window in [1usize, 2] {
                            for fault in 1..=total {
                                let device = restore(&image);
                                let fs = FileSystem::new(device, Options::new(cache)).unwrap();
                                let mut context = Context::new_empty();
                                device.reset_reads();
                                device.fail_read_window(fault, window);
                                let opened = FileSystemOperations::lookup_file(
                                    &fs,
                                    &mut context,
                                    Path::new(path),
                                    AccessFlags::Read.into(),
                                );
                                if opened.is_ok() {
                                    let _ = read_at(&fs, &mut context, offset, length);
                                    device.allow_all();
                                    if let Ok(retried) = read_at(&fs, &mut context, offset, length)
                                    {
                                        checks += 1;
                                        if retried != expected {
                                            wrong += 1;
                                            std::println!(
                                                "retry: WRONG BYTES seed {seed} {path} offset {offset} length {length} window {window} fault {fault}/{total}"
                                            );
                                        }
                                    }
                                    let _ = BaseOperations::close(&fs, &mut context);
                                }
                                std::mem::forget(fs);
                            }
                        }
                    }
                }
            }
            std::println!("retry: {checks} retried reads, {wrong} with wrong bytes");
            assert_eq!(wrong, 0);
        }
    }
}

/// `FileSystem::save_file`: the previous file or the new file, and no other
/// state, after a power loss or an error of the device.
mod save {
    use super::*;
    use crate::attributes::InternalAttributes;
    use alloc::format;
    use alloc::vec;
    use alloc::vec::Vec;
    use file_system::FileSystemOperations;

    const PREVIOUS_USER: u16 = 42;
    const NEW_USER: u16 = 77;

    fn attributes(user: u16) -> Attributes {
        creation_attributes().set_user(UserIdentifier::new(user))
    }

    fn pattern(length: usize, seed: u8) -> Vec<u8> {
        (0..length)
            .map(|index| (index as u8).wrapping_mul(31).wrapping_add(seed))
            .collect()
    }

    /// The contents and the owner of the file, or `None` when the path has no
    /// entry. Each other error is a test failure.
    fn read_back(fs: &FileSystem, path: &Path) -> Option<(Vec<u8>, u16)> {
        let owner = match read_owner(path, fs) {
            Ok(attributes) => attributes.get_user().unwrap().as_u16(),
            Err(io_error::Kind::NotFound) => return None,
            Err(error) => panic!("the entry is not readable: {error:?}"),
        };
        let contents = fs
            .operation(|native| {
                let mut file = File::lookup(native, path, AccessFlags::Read.into())?;
                let mut contents = vec![0u8; file_system::MAXIMUM_SAVE_SIZE + 1];
                let count = file.read(native, &mut contents, 0)?;
                contents.truncate(count);
                file.close(native)?;
                Ok(contents)
            })
            .unwrap();
        Some((contents, owner))
    }

    /// A mounted volume with the previous file, when there is one.
    fn prepare(previous: Option<&[u8]>, path: &Path) -> (&'static FaultDevice, FileSystem) {
        let device = FaultDevice::new(DEVICE_SIZE);
        let fs = format_and_mount(device);
        if let Some(previous) = previous {
            fs.save_file(path, &attributes(PREVIOUS_USER), previous, true)
                .unwrap();
        }
        device.reset_progs();
        (device, fs)
    }

    fn assert_previous_or_new(
        state: Option<(Vec<u8>, u16)>,
        previous: Option<&[u8]>,
        new: &[u8],
        case: &str,
    ) -> bool {
        match state {
            None => {
                assert!(previous.is_none(), "{case}: the previous file is lost");
                false
            }
            Some((contents, NEW_USER)) => {
                assert_eq!(contents, new, "{case}: new owner with other contents");
                true
            }
            Some((contents, PREVIOUS_USER)) => {
                assert_eq!(
                    Some(contents.as_slice()),
                    previous,
                    "{case}: previous owner with other contents"
                );
                false
            }
            Some((_, owner)) => panic!("{case}: unexpected owner {owner}"),
        }
    }

    #[test]
    fn save_is_one_commit_for_a_new_and_for_an_existing_file() {
        let path = Path::new("/file");
        let (device, fs) = prepare(None, path);

        // The contents fit in the directory block (at most one eighth of a
        // block): one program operation, after the one that reserves inodes.
        let first = pattern(40, 1);
        fs.save_file(path, &attributes(PREVIOUS_USER), &first, true)
            .unwrap();
        assert_eq!(device.progs(), 2);
        assert_eq!(read_back(&fs, path), Some((first, PREVIOUS_USER)));

        device.reset_progs();
        let second = pattern(60, 2);
        fs.save_file(path, &attributes(NEW_USER), &second, false)
            .unwrap();
        assert_eq!(device.progs(), 1);
        assert_eq!(read_back(&fs, path), Some((second.clone(), NEW_USER)));

        // Contents of one block: one program operation for the block, then
        // one for the commit.
        device.reset_progs();
        let second = pattern(200, 4);
        fs.save_file(path, &attributes(NEW_USER), &second, false)
            .unwrap();
        assert_eq!(device.progs(), 2);
        assert_eq!(read_back(&fs, path), Some((second, NEW_USER)));

        // Larger contents go to new blocks first. One commit follows.
        let third = pattern(file_system::MAXIMUM_SAVE_SIZE, 3);
        fs.save_file(path, &attributes(PREVIOUS_USER), &third, false)
            .unwrap();
        assert_eq!(read_back(&fs, path), Some((third, PREVIOUS_USER)));
    }

    #[test]
    fn replacement_keeps_the_attributes_that_the_mask_does_not_select() {
        let path = Path::new("/file");
        let (_, fs) = prepare(Some(&pattern(10, 1)), path);

        let change = Attributes::new().set_modification(Time::new(9_000));
        fs.save_file(path, &change, &pattern(20, 2), false).unwrap();

        let mut stored = Attributes::new().set_mask(
            owner_mask() | AttributeFlags::CreationTime | AttributeFlags::ModificationTime,
        );
        FileSystemOperations::get_attributes(&fs, path, &mut stored).unwrap();
        assert_eq!(stored.get_user(), Some(&UserIdentifier::new(PREVIOUS_USER)));
        assert_eq!(stored.get_group(), Some(&GroupIdentifier::new(43)));
        assert_eq!(
            stored.get_permissions(),
            Some(&Permissions::USER_READ_WRITE)
        );
        assert_eq!(stored.get_creation(), Some(&Time::new(1_000)));
        assert_eq!(stored.get_modification(), Some(&Time::new(9_000)));
    }

    #[test]
    fn save_refuses_without_a_change() {
        let path = Path::new("/file");
        let previous = pattern(10, 1);
        let (device, fs) = prepare(Some(&previous), path);
        FileSystemOperations::create_directory(
            &fs,
            Path::new("/directory"),
            &attributes(PREVIOUS_USER).set_kind(Kind::Directory),
        )
        .unwrap();
        device.reset_progs();

        assert_eq!(
            fs.save_file(path, &attributes(NEW_USER), b"new", true),
            Err(io_error::Kind::AlreadyExists)
        );
        assert_eq!(
            fs.save_file(
                Path::new("/directory"),
                &attributes(NEW_USER),
                b"new",
                false
            ),
            Err(io_error::Kind::IsADirectory)
        );
        // A replacement does not change the kind of the entry.
        assert_eq!(
            fs.save_file(
                path,
                &attributes(NEW_USER).set_kind(Kind::SymbolicLink),
                b"new",
                false
            ),
            Err(io_error::Kind::InvalidArgument)
        );
        let too_large = pattern(file_system::MAXIMUM_SAVE_SIZE + 1, 2);
        assert_eq!(
            fs.save_file(path, &attributes(NEW_USER), &too_large, false),
            Err(io_error::Kind::FileTooLarge)
        );
        assert_eq!(device.progs(), 0);
        assert_eq!(read_back(&fs, path), Some((previous, PREVIOUS_USER)));
    }

    #[test]
    fn save_refuses_another_kind_without_a_change() {
        let link = Path::new("/link");
        let target = pattern(10, 1);
        let (device, fs) = prepare(None, link);
        let link_attributes = attributes(PREVIOUS_USER).set_kind(Kind::SymbolicLink);
        // An exclusive save makes each kind of entry, but not a directory.
        fs.save_file(link, &link_attributes, &target, true).unwrap();
        device.reset_progs();

        // The entry is not a regular file, also when the attributes agree.
        for new in [attributes(NEW_USER), link_attributes] {
            assert_eq!(
                fs.save_file(link, &new, b"new", false),
                Err(io_error::Kind::InvalidArgument)
            );
        }
        let other = Path::new("/other");
        for exclusive in [false, true] {
            assert_eq!(
                fs.save_file(
                    other,
                    &attributes(NEW_USER).set_kind(Kind::Directory),
                    b"new",
                    exclusive
                ),
                Err(io_error::Kind::InvalidArgument)
            );
        }
        assert_eq!(device.progs(), 0);
        assert_eq!(read_back(&fs, link), Some((target, PREVIOUS_USER)));
        assert_eq!(read_back(&fs, other), None);
    }

    /// Store `attributes` as the attributes of `/file`, without a check.
    fn store_attributes(fs: &FileSystem, attributes: &InternalAttributes) {
        fs.operation(|native| {
            crate::convert_result(unsafe {
                crate::littlefs::lfs_setattr(
                    native,
                    c"/file".as_ptr(),
                    InternalAttributes::IDENTIFIER,
                    attributes.as_bytes().as_ptr().cast(),
                    attributes.as_bytes().len() as u32,
                )
            })
        })
        .unwrap();
    }

    /// The entry of a replacement of `/file` that changes no attribute.
    fn stored_entry(fs: &FileSystem) -> crate::file::Entry {
        fs.operation(|native| {
            File::prepare_save(native, Path::new("/file"), &Attributes::new(), 0, false)
        })
        .unwrap()
    }

    #[test]
    fn save_refuses_an_entry_with_an_unknown_kind() {
        let path = Path::new("/file");
        let previous = pattern(10, 1);
        let (device, fs) = prepare(Some(&previous), path);
        let entry = stored_entry(&fs);
        let mut unknown = entry.attributes.clone();
        unknown.kind = 200;
        store_attributes(&fs, &unknown);
        device.reset_progs();

        assert_eq!(
            fs.save_file(path, &attributes(NEW_USER), b"new", false),
            Err(io_error::Kind::CorruptData)
        );
        assert_eq!(device.progs(), 0);
        store_attributes(&fs, &entry.attributes);
        assert_eq!(read_back(&fs, path), Some((previous, PREVIOUS_USER)));
    }

    /// The comparison that gives the result of a save after an error of its
    /// commit.
    #[test]
    fn holds_compares_the_attributes_and_the_contents() {
        let path = Path::new("/file");
        // More than one part of the comparison (64 bytes).
        let contents = pattern(150, 1);
        let (_, fs) = prepare(Some(&contents), path);
        let entry = stored_entry(&fs);
        let holds = |entry: &crate::file::Entry, contents: &[u8]| {
            fs.operation(|native| File::holds(native, entry, contents))
        };

        assert_eq!(holds(&entry, &contents), Ok(true));
        for position in [0, 64, 149] {
            let mut other = contents.clone();
            other[position] ^= 1;
            assert_eq!(holds(&entry, &other), Ok(false), "byte {position}");
        }
        for length in [0, 64, 128, 149] {
            assert_eq!(holds(&entry, &contents[..length]), Ok(false), "{length}");
        }
        let longer = pattern(151, 1);
        assert_eq!(holds(&entry, &longer), Ok(false));

        let mut other = stored_entry(&fs);
        other.attributes.user = UserIdentifier::new(NEW_USER);
        assert_eq!(holds(&other, &contents), Ok(false));

        let mut unknown = entry.attributes.clone();
        unknown.kind = 200;
        store_attributes(&fs, &unknown);
        assert_eq!(holds(&entry, &contents), Err(io_error::Kind::CorruptData));

        // An entry without attributes, then no entry.
        fs.operation(|native| {
            crate::convert_result(unsafe {
                crate::littlefs::lfs_removeattr(
                    native,
                    c"/file".as_ptr(),
                    InternalAttributes::IDENTIFIER,
                )
            })
        })
        .unwrap();
        assert_eq!(holds(&entry, &contents), Ok(false));
        FileSystemOperations::remove(&fs, path).unwrap();
        assert_eq!(holds(&entry, &contents), Ok(false));
    }

    /// One failed program operation in the commit, then each read from a given
    /// position fails. The driver cannot always read the entry back.
    fn check_each_failed_check(
        path: &Path,
        change: impl Fn(&FileSystem) -> Result<()>,
        state: impl Fn(&FileSystem) -> Option<u16>,
    ) {
        let volume = || {
            let (device, fs) = prepare(Some(&pattern(40, 1)), Path::new("/file"));
            device.reset_reads();
            (device, fs)
        };
        let (probe, fs) = volume();
        let previous = state(&fs);
        probe.reset_progs();
        change(&fs).unwrap();
        assert_eq!(state(&fs), Some(NEW_USER));
        let commit = probe.progs();

        // Without failed reads, the check finds the previous state.
        let (device, fs) = volume();
        device.fail_at(commit);
        assert_eq!(change(&fs), Err(io_error::Kind::InputOutput));
        let reads = device.reads();

        let mut unknown = 0;
        for position in 1..=reads {
            let (device, fs) = volume();
            device.fail_at(commit);
            device.fail_read_window(position, usize::MAX);
            let result = change(&fs);
            let programmed = device.progs() == commit;
            device.allow_all();
            let case = format!("{path:?}, read {position} of {reads}: {result:?}");
            match result {
                Err(io_error::Kind::InvalidState) => unknown += 1,
                // Only a failed read before the program operation of the
                // commit tells that the volume has the previous state.
                Err(io_error::Kind::InputOutput) => assert!(!programmed, "{case}"),
                _ => panic!("{case}"),
            }
            assert_eq!(state(&fs), previous, "{case}");
            // The device works again, and so does the same mount.
            assert_eq!(change(&fs), Ok(()), "{case}");
            assert_eq!(state(&fs), Some(NEW_USER), "{case}");
            std::mem::forget(fs);
        }
        assert!(unknown > 1, "the check of {path:?} has no failed read");
    }

    #[test]
    fn failed_check_of_the_volume_gives_an_invalid_state() {
        let owner = |fs: &FileSystem, path: &Path| match read_owner(path, fs) {
            Ok(attributes) => Some(attributes.get_user().unwrap().as_u16()),
            Err(io_error::Kind::NotFound) => None,
            Err(error) => panic!("the entry is not readable: {error:?}"),
        };

        let path = Path::new("/file");
        check_each_failed_check(
            path,
            |fs| fs.save_file(path, &attributes(NEW_USER), &pattern(300, 2), false),
            |fs| owner(fs, path),
        );
        let path = Path::new("/directory");
        check_each_failed_check(
            path,
            |fs| {
                let attributes = attributes(NEW_USER).set_kind(Kind::Directory);
                FileSystemOperations::create_directory(fs, path, &attributes)
            },
            |fs| owner(fs, path),
        );
    }

    #[test]
    fn power_loss_during_save_leaves_the_previous_or_the_new_file() {
        let path = Path::new("/file");
        let previous_states = [None, Some(pattern(40, 1)), Some(pattern(700, 2))];
        let mut saw_previous = false;
        let mut saw_new = false;

        for previous in &previous_states {
            let previous = previous.as_deref();
            for length in [0, 90, 300, 2_000] {
                let new = pattern(length, 9);

                let (probe, fs) = prepare(previous, path);
                fs.save_file(path, &attributes(NEW_USER), &new, false)
                    .unwrap();
                let total = probe.progs();
                std::mem::forget(fs);

                // `torn == false`: the power loss comes after `position`
                // program operations. `torn == true`: half of the program
                // operation `position` reaches the device.
                for torn in [false, true] {
                    for position in (torn as usize)..=total {
                        let (device, fs) = prepare(previous, path);
                        if torn {
                            device.torn_at(position);
                        } else {
                            device.fail_after(position);
                        }
                        let _ = fs.save_file(path, &attributes(NEW_USER), &new, false);
                        std::mem::forget(fs);

                        device.allow_all();
                        let fs = FileSystem::new(device, options()).unwrap();
                        let case = format!(
                            "previous {:?}, new {length}, torn {torn}, position {position}",
                            previous.map(<[u8]>::len)
                        );
                        if assert_previous_or_new(read_back(&fs, path), previous, &new, &case) {
                            saw_new = true;
                        } else {
                            saw_previous = true;
                        }
                        // The volume accepts a save after the recovery.
                        fs.save_file(path, &attributes(NEW_USER), &new, false)
                            .unwrap();
                        assert_eq!(read_back(&fs, path), Some((new.clone(), NEW_USER)));
                        std::mem::forget(fs);
                    }
                }
            }
        }
        assert!(saw_previous && saw_new);
    }

    #[test]
    fn failed_program_during_save_reports_the_state_of_the_volume() {
        let path = Path::new("/file");
        let previous_states = [None, Some(pattern(40, 1)), Some(pattern(700, 2))];

        for previous in &previous_states {
            let previous = previous.as_deref();
            for length in [90, 2_000] {
                let new = pattern(length, 9);

                let (probe, fs) = prepare(previous, path);
                fs.save_file(path, &attributes(NEW_USER), &new, false)
                    .unwrap();
                let total = probe.progs();
                std::mem::forget(fs);

                for position in 1..=total {
                    let (device, fs) = prepare(previous, path);
                    device.fail_at(position);
                    let result = fs.save_file(path, &attributes(NEW_USER), &new, false);
                    device.allow_all();

                    let case = format!(
                        "previous {:?}, new {length}, position {position}: {result:?}",
                        previous.map(<[u8]>::len)
                    );
                    // The same mount continues, and the result tells the state.
                    let is_new =
                        assert_previous_or_new(read_back(&fs, path), previous, &new, &case);
                    match result {
                        Ok(()) => assert!(is_new, "{case}"),
                        Err(io_error::Kind::InvalidState) => {}
                        Err(_) => assert!(!is_new, "{case}"),
                    }

                    let last = pattern(length + 1, 5);
                    fs.save_file(path, &attributes(NEW_USER), &last, false)
                        .unwrap();
                    drop(fs);
                    let fs = FileSystem::new(device, options()).unwrap();
                    assert_eq!(read_back(&fs, path), Some((last, NEW_USER)));
                    std::mem::forget(fs);
                }
            }
        }
    }

    #[test]
    fn open_reader_keeps_the_previous_contents() {
        let path = Path::new("/file");
        let previous = pattern(700, 1);
        let (_, fs) = prepare(Some(&previous), path);

        let mut reader = fs
            .operation(|native| File::lookup(native, path, AccessFlags::Read.into()))
            .unwrap();
        // A flush must not release the blocks that the reader uses.
        let other = Path::new("/other");
        fs.save_file(path, &attributes(NEW_USER), &pattern(900, 39), false)
            .unwrap();
        fs.operation(|native| reader.flush(native)).unwrap();
        for round in 0..40 {
            fs.save_file(other, &attributes(NEW_USER), &pattern(900, round), false)
                .unwrap();
        }
        let read = fs
            .operation(|native| {
                let mut contents = vec![0u8; 1_024];
                let count = reader.read(native, &mut contents, 0)?;
                contents.truncate(count);
                reader.close(native)?;
                Ok(contents)
            })
            .unwrap();
        assert_eq!(read, previous);
        assert_eq!(read_back(&fs, path), Some((pattern(900, 39), NEW_USER)));
    }

    #[test]
    fn open_writer_makes_the_save_fail() {
        let path = Path::new("/file");
        let previous = pattern(40, 1);
        let (device, fs) = prepare(Some(&previous), path);

        let mut writer = fs
            .operation(|native| File::lookup(native, path, AccessFlags::READ_WRITE.into()))
            .unwrap();
        assert_eq!(
            fs.save_file(path, &attributes(NEW_USER), b"new", false),
            Err(io_error::Kind::ResourceBusy)
        );
        assert_eq!(device.progs(), 0);
        fs.operation(|native| writer.close(native)).unwrap();

        fs.save_file(path, &attributes(NEW_USER), b"new", false)
            .unwrap();
        assert_eq!(read_back(&fs, path), Some((b"new".to_vec(), NEW_USER)));
    }

    #[test]
    fn full_volume_keeps_the_previous_file() {
        let path = Path::new("/file");
        let previous = pattern(40, 1);
        let (_, fs) = prepare(Some(&previous), path);

        let filler = pattern(file_system::MAXIMUM_SAVE_SIZE, 7);
        let mut count = 0;
        let error = loop {
            let name = format!("/filler{count}");
            match fs.save_file(Path::new(&name), &attributes(PREVIOUS_USER), &filler, true) {
                Ok(()) => count += 1,
                Err(error) => {
                    assert_eq!(read_back(&fs, Path::new(&name)), None);
                    break error;
                }
            }
        };
        assert_eq!(error, io_error::Kind::NoSpace);
        assert!(count > 4);

        assert_eq!(
            fs.save_file(path, &attributes(NEW_USER), &filler, false),
            Err(io_error::Kind::NoSpace)
        );
        assert_eq!(read_back(&fs, path), Some((previous, PREVIOUS_USER)));

        // The blocks of the failed saves are free again.
        FileSystemOperations::remove(&fs, Path::new("/filler0")).unwrap();
        fs.save_file(path, &attributes(NEW_USER), &filler, false)
            .unwrap();
        assert_eq!(read_back(&fs, path), Some((filler, NEW_USER)));
    }
}

/// `FileSystem::save_file` while directories move and split. With a wear
/// levelling count of 2, each second commit moves the directory to new blocks,
/// and LittleFS then changes its root in RAM before the volume names the new
/// blocks.
mod save_with_moves {
    use super::*;
    use alloc::format;
    use alloc::vec::Vec;
    use file_system::FileSystemOperations;

    const PREVIOUS_USER: u16 = 42;
    const NEW_USER: u16 = 77;

    fn moving_options() -> Options {
        options().set_block_cycles(2)
    }

    fn attributes(user: u16) -> Attributes {
        creation_attributes().set_user(UserIdentifier::new(user))
    }

    fn pattern(length: usize, seed: u8) -> Vec<u8> {
        (0..length).map(|index| (index as u8) ^ seed).collect()
    }

    fn read_back(fs: &FileSystem, path: &Path) -> Option<(Vec<u8>, u16)> {
        let owner = match read_owner(path, fs) {
            Ok(attributes) => attributes.get_user().unwrap().as_u16(),
            Err(io_error::Kind::NotFound) => return None,
            Err(error) => panic!("the entry is not readable: {error:?}"),
        };
        let contents = fs
            .operation(|native| {
                let mut file = File::lookup(native, path, AccessFlags::Read.into())?;
                let mut contents = alloc::vec![0u8; 1024];
                let count = file.read(native, &mut contents, 0)?;
                contents.truncate(count);
                file.close(native)?;
                Ok(contents)
            })
            .unwrap();
        Some((contents, owner))
    }

    /// A volume after `saves` saves of `/file`, so that the next save meets
    /// each phase of the moves of the root.
    fn prepare(saves: u8) -> (&'static FaultDevice, FileSystem) {
        let device = FaultDevice::new(DEVICE_SIZE);
        FileSystem::format(device, moving_options()).unwrap();
        let fs = FileSystem::new(device, moving_options()).unwrap();
        for round in 0..=saves {
            fs.save_file(
                Path::new("/file"),
                &attributes(PREVIOUS_USER),
                &pattern(40, round),
                false,
            )
            .unwrap();
        }
        device.reset_progs();
        device.reset_reads();
        (device, fs)
    }

    /// Fail one program operation or one read of a save, at each position.
    /// `Ok` must mean the new file on the volume, and an error the previous
    /// one. The mount then continues: a later save that returns `Ok` must be
    /// on the volume too.
    fn check_each_failed_operation(read_faults: bool, steps: usize) {
        let path = Path::new("/file");
        let other = Path::new("/other");
        let new = pattern(41, 200);

        for saves in (0..40u8).step_by(steps) {
            let (probe, fs) = prepare(saves);
            fs.save_file(path, &attributes(NEW_USER), &new, false)
                .unwrap();
            let total = if read_faults {
                probe.reads()
            } else {
                probe.progs()
            };
            std::mem::forget(fs);

            for position in 1..=total {
                let (device, fs) = prepare(saves);
                if read_faults {
                    device.fail_read_at(position);
                } else {
                    device.fail_at(position);
                }
                let result = fs.save_file(path, &attributes(NEW_USER), &new, false);
                device.allow_all();
                let later = fs.save_file(other, &attributes(NEW_USER), &new, false);
                std::mem::forget(fs);

                // A new mount shows what the volume holds.
                let fs = FileSystem::new(device, moving_options()).unwrap();
                let case = format!("{saves} saves, position {position} of {total}: {result:?}");
                let stored = read_back(&fs, path);
                let is_new = stored == Some((new.clone(), NEW_USER));
                let is_previous = stored == Some((pattern(40, saves), PREVIOUS_USER));
                match result {
                    Ok(()) => assert!(is_new, "{case}, but the volume has {stored:?}"),
                    Err(io_error::Kind::InvalidState) => assert!(is_new || is_previous, "{case}"),
                    Err(_) => assert!(is_previous, "{case}, but the volume has {stored:?}"),
                }
                // No handle is open and the device works again: the mount
                // continues or is replaced, and the later save is stored.
                assert_eq!(later, Ok(()), "{case}: the volume stopped");
                assert_eq!(
                    read_back(&fs, other),
                    Some((new.clone(), NEW_USER)),
                    "{case}: a later save is lost"
                );
                std::mem::forget(fs);
            }
        }
    }

    #[test]
    fn failed_program_during_a_move_reports_the_state_of_the_volume() {
        check_each_failed_operation(false, 1);
    }

    #[test]
    fn failed_read_during_a_move_reports_the_state_of_the_volume() {
        check_each_failed_operation(true, 1);
    }

    /// Fail one program operation or one read of `operation` at each position,
    /// then save a file through the same mount. `Ok` of that save must mean that
    /// a new mount finds the file. With `new_mount`, `operation` is the first
    /// one of its mount.
    fn check_save_after_each_failed(
        operation: impl Fn(&FileSystem) -> Result<()>,
        new_mount: bool,
    ) {
        let other = Path::new("/other");
        let new = pattern(41, 200);

        for read_faults in [false, true] {
            for saves in (1..40u8).step_by(2) {
                let start = || {
                    let (device, fs) = prepare(saves);
                    if !new_mount {
                        return (device, fs);
                    }
                    std::mem::forget(fs);
                    let fs = FileSystem::new(device, moving_options()).unwrap();
                    device.reset_progs();
                    device.reset_reads();
                    (device, fs)
                };

                let (probe, fs) = start();
                operation(&fs).unwrap();
                let total = if read_faults {
                    probe.reads()
                } else {
                    probe.progs()
                };
                std::mem::forget(fs);

                for position in 1..=total {
                    let (device, fs) = start();
                    if read_faults {
                        device.fail_read_at(position);
                    } else {
                        device.fail_at(position);
                    }
                    let result = operation(&fs);
                    device.allow_all();
                    let later = fs.save_file(other, &attributes(NEW_USER), &new, false);
                    std::mem::forget(fs);

                    let case = format!(
                        "read {read_faults}, {saves} saves, position {position} of {total}: {result:?}"
                    );
                    assert_eq!(later, Ok(()), "{case}: the volume stopped");
                    let fs = FileSystem::new(device, moving_options()).unwrap();
                    assert_eq!(
                        read_back(&fs, other),
                        Some((new.clone(), NEW_USER)),
                        "{case}: a later save is lost"
                    );
                    std::mem::forget(fs);
                }
            }
        }
    }

    /// The first new file of a mount also reserves inodes, in its own commit.
    #[test]
    fn save_after_a_failed_first_creation_is_stored() {
        check_save_after_each_failed(
            |fs| fs.save_file(Path::new("/new"), &attributes(NEW_USER), &[1; 40], true),
            true,
        );
    }

    #[test]
    fn save_after_a_failed_attribute_change_is_stored() {
        let attributes = Attributes::new().set_user(UserIdentifier::new(NEW_USER));
        check_save_after_each_failed(
            |fs| {
                file_system::FileSystemOperations::set_attributes(
                    fs,
                    Path::new("/file"),
                    &attributes,
                )
            },
            false,
        );
    }

    #[test]
    fn save_after_a_failed_close_is_stored() {
        check_save_after_each_failed(
            |fs| {
                fs.operation(|native| {
                    let path = Path::new("/file");
                    let mut file = File::lookup(native, path, AccessFlags::Write.into())?;
                    let written = file.write(native, &[9; 40], 0);
                    let closed = file.close(native);
                    written.and(closed)
                })
            },
            false,
        );
    }

    fn set_user(fs: &FileSystem, path: &str, user: u16) -> Result<()> {
        file_system::FileSystemOperations::set_attributes(
            fs,
            Path::new(path),
            &Attributes::new().set_user(UserIdentifier::new(user)),
        )
    }

    /// Leave `free` blocks, all others are in `path`.
    fn fill(fs: &FileSystem, path: &str, free: usize) {
        fs.operation(|native| {
            let flags = Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None);
            let mut file = File::lookup(native, Path::new(path), flags)?;
            let block_size = unsafe { (*native.cfg).block_size } as usize;
            let used = unsafe { crate::littlefs::lfs_fs_size(native) } as usize;
            let blocks = native.block_count as usize - used - free;
            // Each block after the first one holds its links to earlier blocks.
            let size: usize = (0..blocks)
                .map(|index| match index {
                    0 => block_size,
                    _ => block_size - 4 * (index.trailing_zeros() as usize + 1),
                })
                .sum();
            for position in (0..size).step_by(256) {
                let part = &[0xEE; 256][..(size - position).min(256)];
                file.write(native, part, position as Size)?;
            }
            file.close(native)
        })
        .unwrap();
    }

    /// Create files in `directory` until the volume refuses a name of `length`
    /// bytes.
    fn fill_directory(fs: &FileSystem, directory: &str, length: usize) {
        let mut padding = 100;
        for entry in 0.. {
            let path = loop {
                let path = format!("{directory}/{entry:03}{}", "p".repeat(padding));
                let created = file_system::FileSystemOperations::create_file(
                    fs,
                    Path::new(&path),
                    &attributes(PREVIOUS_USER),
                );
                match created {
                    Ok(()) => break Some(path),
                    Err(error) => assert_eq!(error, io_error::Kind::NoSpace),
                }
                if padding == length {
                    break None;
                }
                padding -= 1;
            };
            if path.is_none() {
                return;
            }
        }
    }

    /// A directory moves to a new block, and its parent has no space for the
    /// commit that names this block. There is no error of the device. Return
    /// the number of volumes with this state.
    fn check_no_space_in_the_parent(device_size: usize, cycles: &[u16]) -> usize {
        use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

        let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
        let mut states = 0;
        for &block_cycles in cycles {
            for length in 0..40 {
                let options = options().set_block_cycles(block_cycles);
                let device = FaultDevice::new(device_size);
                FileSystem::format(device, options).unwrap();
                let fs = FileSystem::new(device, options).unwrap();
                fs.create_directory(Path::new("/d"), &kind).unwrap();
                for path in ["/d/open", "/d/x"] {
                    fs.save_file(Path::new(path), &attributes(PREVIOUS_USER), &[1; 8], false)
                        .unwrap();
                }
                fs.create_directory(Path::new("/z"), &kind).unwrap();
                fill(&fs, "/z/fill", 1);
                fill_directory(&fs, "", length);

                let mut writer = Context::new_empty();
                let flags = AccessFlags::READ_WRITE.into();
                fs.lookup_file(&mut writer, Path::new("/d/open"), flags)
                    .unwrap();
                let changes = 4 * u32::from(block_cycles) + 8;
                let Some(error) =
                    (0..changes).find_map(|change| set_user(&fs, "/d/x", change as u16).err())
                else {
                    BaseOperations::close(&fs, &mut writer).unwrap();
                    continue;
                };
                assert_eq!(error, io_error::Kind::NoSpace);
                states += 1;

                let case = format!("{block_cycles} cycles, name of {length} bytes");
                let data = pattern(8, 100);
                let stored = fs
                    .write_sync(&mut writer, &data, 0)
                    .and_then(|_| fs.flush_sync(&mut writer));
                let removed = FileSystemOperations::remove(&fs, Path::new("/z/fill"));
                // These saves reuse the blocks that the volume does not name.
                for step in 0..24u8 {
                    let path = format!("/z/{}", step % 12);
                    let _ = fs.save_file(
                        Path::new(&path),
                        &attributes(PREVIOUS_USER),
                        &pattern(600, step),
                        false,
                    );
                }
                std::mem::forget((fs, writer));

                let fs = FileSystem::new(device, options).unwrap();
                let expected = if stored.is_ok() {
                    data
                } else {
                    [1; 8].to_vec()
                };
                assert_eq!(
                    read_back(&fs, Path::new("/d/open")),
                    Some((expected, PREVIOUS_USER)),
                    "{case}: flush {stored:?}, removal {removed:?}"
                );
                assert!(read_back(&fs, Path::new("/d/x")).is_some(), "{case}");
                std::mem::forget(fs);
            }
        }
        states
    }

    #[test]
    fn no_space_in_the_parent_of_a_moved_directory_loses_no_file() {
        let states = check_no_space_in_the_parent(512 * 40, &[4, 10]);
        assert!(states > 0);
    }

    #[test]
    fn no_space_in_the_parent_loses_no_file_with_large_blocks() {
        let states = check_no_space_in_the_parent(4096 * 40, &[4]);
        assert!(states > 0);
    }

    /// The removal of a directory gives its part of the global state to the
    /// directory before it. If that one has no space, the next commit must not
    /// contain a part of this state: a new mount would complete a rename that
    /// is complete, and delete another file.
    #[test]
    fn no_space_in_a_removal_deletes_no_other_file() {
        use file_system::FileSystemOperations;

        let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
        let mut states = 0;
        for length in 0..40 {
            let device = FaultDevice::new(512 * 40);
            let options = options().set_block_cycles(500);
            FileSystem::format(device, options).unwrap();
            let fs = FileSystem::new(device, options).unwrap();
            // The list of directories is: root, z, before, new, old.
            for path in ["/old", "/new", "/before", "/z"] {
                fs.create_directory(Path::new(path), &kind).unwrap();
            }
            for path in ["/old/a", "/old/b", "/z/other"] {
                fs.save_file(Path::new(path), &attributes(PREVIOUS_USER), &[1; 8], true)
                    .unwrap();
            }
            // The record of this rename stays in `new` and in `old`.
            fs.rename(Path::new("/old/a"), Path::new("/new/a")).unwrap();
            FileSystemOperations::remove(&fs, Path::new("/new/a")).unwrap();
            fill(&fs, "/z/fill", 0);
            fill_directory(&fs, "/before", length);

            let removed = FileSystemOperations::remove(&fs, Path::new("/new"));
            if removed.is_err() {
                assert_eq!(removed, Err(io_error::Kind::NoSpace));
                states += 1;
            }
            let _ = set_user(&fs, "/z/other", NEW_USER);
            std::mem::forget(fs);

            let fs = FileSystem::new(device, options).unwrap();
            let _ = set_user(&fs, "/z/other", PREVIOUS_USER);
            assert_eq!(
                read_back(&fs, Path::new("/old/b")),
                Some(([1; 8].to_vec(), PREVIOUS_USER)),
                "name of {length} bytes: removal {removed:?}"
            );
            std::mem::forget(fs);
        }
        assert!(states > 0);
    }

    /// LittleFS moves the root out of the superblock pair before it writes this
    /// pair, and returns `NoSpace` when the pair does not store the data.
    #[test]
    fn worn_superblock_never_reports_lost_data_as_stored() {
        let mut errors = 0;
        for saves in 0..12 {
            let (device, fs) = prepare(saves);
            device.wear_out_superblock();
            for round in 0..20u8 {
                let contents = pattern(40, 100 + round);
                let saved = fs.save_file(
                    Path::new("/file"),
                    &attributes(PREVIOUS_USER),
                    &contents,
                    false,
                );
                let changed = set_user(&fs, "/file", NEW_USER + u16::from(round));
                errors += usize::from(changed.is_err());
                let volume = FileSystem::new(device, moving_options()).unwrap();
                let (stored, user) = read_back(&volume, Path::new("/file")).unwrap();
                std::mem::forget(volume);
                let case = format!("{saves} saves, round {round}: {saved:?}, {changed:?}");
                assert!(saved.is_err() || stored == contents, "{case}");
                assert!(
                    changed.is_err() || user == NEW_USER + u16::from(round),
                    "{case}"
                );
            }
            std::mem::forget(fs);
        }
        assert!(errors > 0);
    }

    /// The blocks that the list of directories names.
    fn count_used_blocks(fs: &FileSystem) -> i32 {
        fs.operation(|native| Ok(unsafe { crate::littlefs::lfs_fs_size(native) }))
            .unwrap()
    }

    /// One failed read or program at each position of the removal of a
    /// directory. When the directory is gone, its two blocks must be free after
    /// a new mount and one change.
    #[test]
    fn failed_removal_of_a_directory_loses_no_block() {
        use file_system::FileSystemOperations;

        let path = Path::new("/directory");
        let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
        let mut removed_with_an_error = 0;
        for read_faults in [false, true] {
            for saves in 0..12 {
                let start = || {
                    let (device, fs) = prepare(saves);
                    fs.create_directory(path, &kind).unwrap();
                    device.reset_progs();
                    device.reset_reads();
                    (device, fs)
                };
                let change = |fs: &FileSystem| {
                    let saved = fs.save_file(
                        Path::new("/file"),
                        &attributes(PREVIOUS_USER),
                        &pattern(40, 0),
                        false,
                    );
                    assert_eq!(saved, Ok(()));
                };
                let (probe, fs) = start();
                FileSystemOperations::remove(&fs, path).unwrap();
                let total = match read_faults {
                    true => probe.reads(),
                    false => probe.progs(),
                };
                change(&fs);
                let expected = count_used_blocks(&fs);
                std::mem::forget(fs);

                for position in 1..=total {
                    let (device, fs) = start();
                    match read_faults {
                        true => device.fail_read_at(position),
                        false => device.fail_at(position),
                    }
                    let result = FileSystemOperations::remove(&fs, path);
                    device.allow_all();
                    change(&fs);
                    std::mem::forget(fs);

                    let fs = FileSystem::new(device, moving_options()).unwrap();
                    change(&fs);
                    if read_owner(path, &fs) == Err(io_error::Kind::NotFound) {
                        removed_with_an_error += usize::from(result.is_err());
                        assert_eq!(
                            count_used_blocks(&fs),
                            expected,
                            "read {read_faults}, {saves} saves, position {position}: {result:?}"
                        );
                    }
                    std::mem::forget(fs);
                }
            }
        }
        assert!(removed_with_an_error > 0);
    }

    /// Overwrite both blocks of a directory.
    fn damage_directory(device: &FaultDevice, fs: &FileSystem, path: &core::ffi::CStr) {
        let pair = fs
            .operation(|native| {
                let mut directory = crate::littlefs::lfs_dir_t::default();
                unsafe {
                    crate::littlefs::lfs_dir_open(native, &mut directory, path.as_ptr());
                    crate::littlefs::lfs_dir_close(native, &mut directory);
                }
                Ok(directory.m.pair)
            })
            .unwrap();
        for block in pair {
            let position = Size::from(block) * 512;
            file_system::SynchronousOperations::write_sync(
                &device.inner,
                &mut file_system::Context::new_empty(),
                &[0x5A; 512],
                position,
            )
            .unwrap();
        }
    }

    /// A removal that fails before it changes the volume needs no new mount. A
    /// new mount reads each directory, so a damaged one would then stop all
    /// operations.
    #[test]
    fn failed_removal_in_a_damaged_directory_does_not_stop_the_volume() {
        use file_system::FileSystemOperations;

        let (device, fs) = prepare(0);
        let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
        fs.create_directory(Path::new("/bad"), &kind).unwrap();
        damage_directory(device, &fs, c"/bad");
        for path in ["/bad/x", "/bad"] {
            assert_eq!(
                FileSystemOperations::remove(&fs, Path::new(path)),
                Err(io_error::Kind::CorruptData)
            );
            assert!(read_back(&fs, Path::new("/file")).is_some(), "{path}");
        }
        std::mem::forget(fs);
    }

    /// The removal of an intact directory reads the list of directories, and
    /// finds a damaged one before it. The entry is gone and the change is not
    /// complete, but the reads and the open files continue.
    #[test]
    fn failed_removal_beside_a_damaged_directory_does_not_stop_the_reads() {
        use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

        // No directory moves: a move of the root would also find the damage.
        let device = FaultDevice::new(DEVICE_SIZE);
        let options = options().set_block_cycles(500);
        FileSystem::format(device, options).unwrap();
        let fs = FileSystem::new(device, options).unwrap();
        let owner = attributes(PREVIOUS_USER);
        for path in ["/file", "/open"] {
            fs.save_file(Path::new(path), &owner, &[1; 40], true)
                .unwrap();
        }
        let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
        // LittleFS adds a new directory at the start of the list.
        for path in ["/intact", "/bad"] {
            fs.create_directory(Path::new(path), &kind).unwrap();
        }
        let mut writer = Context::new_empty();
        let flags = AccessFlags::READ_WRITE.into();
        fs.lookup_file(&mut writer, Path::new("/open"), flags)
            .unwrap();
        damage_directory(device, &fs, c"/bad");

        let intact = Path::new("/intact");
        assert_eq!(
            FileSystemOperations::remove(&fs, intact),
            Err(io_error::Kind::CorruptData)
        );
        for _ in 0..2 {
            assert_eq!(read_owner(intact, &fs), Err(io_error::Kind::NotFound));
            assert!(read_back(&fs, Path::new("/file")).is_some());
            // Each change by a path first repairs the list.
            assert_eq!(
                FileSystemOperations::remove(&fs, Path::new("/file")),
                Err(io_error::Kind::CorruptData)
            );
        }
        fs.write_sync(&mut writer, &[3; 40], 0).unwrap();
        assert_eq!(fs.flush_sync(&mut writer), Ok(()));
        BaseOperations::close(&fs, &mut writer).unwrap();
        assert_eq!(
            read_back(&fs, Path::new("/open")).unwrap().0,
            [3; 40].to_vec()
        );
        std::mem::forget(fs);
    }

    /// A power cut stops the removal of a directory, and its repair has no
    /// space. Each new try must not add the global state of the removed
    /// directory again: a new mount would then complete a rename that is
    /// complete, and delete another file.
    #[test]
    fn repair_without_space_deletes_no_other_file() {
        use file_system::FileSystemOperations;

        let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
        for length in [0, 13, 26] {
            let device = FaultDevice::new(512 * 40);
            let options = options().set_block_cycles(500);
            FileSystem::format(device, options).unwrap();
            let fs = FileSystem::new(device, options).unwrap();
            for path in ["/old", "/new", "/before", "/z"] {
                fs.create_directory(Path::new(path), &kind).unwrap();
            }
            for path in ["/old/a", "/old/b", "/z/other"] {
                fs.save_file(Path::new(path), &attributes(PREVIOUS_USER), &[1; 8], true)
                    .unwrap();
            }
            fs.rename(Path::new("/old/a"), Path::new("/new/a")).unwrap();
            FileSystemOperations::remove(&fs, Path::new("/new/a")).unwrap();
            fill(&fs, "/z/fill", 0);
            fill_directory(&fs, "/before", length);
            // The first program operation deletes the entry.
            device.reset_progs();
            device.fail_after(1);
            assert!(FileSystemOperations::remove(&fs, Path::new("/new")).is_err());
            std::mem::forget(fs);
            device.allow_all();

            for _ in 0..2 {
                let fs = FileSystem::new(device, options).unwrap();
                for user in 0..3 {
                    assert_eq!(
                        set_user(&fs, "/z/other", user),
                        Err(io_error::Kind::NoSpace)
                    );
                }
                assert!(read_back(&fs, Path::new("/old/b")).is_some(), "{length}");
                std::mem::forget(fs);
            }
        }
    }

    /// A full directory refuses the data of one file. The volume did not
    /// change, so the other open files continue.
    #[test]
    fn no_space_before_a_commit_keeps_the_open_files() {
        use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

        let device = FaultDevice::new(512 * 40);
        let options = options().set_block_cycles(500);
        FileSystem::format(device, options).unwrap();
        let fs = FileSystem::new(device, options).unwrap();
        let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
        fs.create_directory(Path::new("/d"), &kind).unwrap();
        for path in ["/d/small", "/d/open", "/other"] {
            fs.save_file(Path::new(path), &attributes(PREVIOUS_USER), &[1; 8], true)
                .unwrap();
        }
        fill(&fs, "/fill", 0);
        fill_directory(&fs, "/d", 0);

        let open = |path| {
            let mut file = Context::new_empty();
            fs.lookup_file(&mut file, Path::new(path), AccessFlags::READ_WRITE.into())
                .unwrap();
            file
        };
        let [mut small, mut neighbour, mut other] = ["/d/small", "/d/open", "/other"].map(open);
        fs.write_sync(&mut small, &[2; 60], 0).unwrap();
        assert_eq!(fs.flush_sync(&mut small), Err(io_error::Kind::NoSpace));
        for file in [&mut neighbour, &mut other] {
            fs.write_sync(file, &[3; 8], 0).unwrap();
            assert_eq!(fs.flush_sync(file), Ok(()));
            BaseOperations::close(&fs, file).unwrap();
        }
        let _ = BaseOperations::close(&fs, &mut small);
        std::mem::forget(fs);

        let fs = FileSystem::new(device, options).unwrap();
        for (path, contents) in [("/d/small", 1), ("/d/open", 3), ("/other", 3)] {
            assert_eq!(
                read_back(&fs, Path::new(path)),
                Some(([contents; 8].to_vec(), PREVIOUS_USER)),
                "{path}"
            );
        }
        std::mem::forget(fs);
    }

    /// One step of a program that has a file open for writing.
    #[derive(Clone, Copy, Debug)]
    enum Step {
        /// Write this number of bytes at this position.
        Write(usize, usize),
        Flush,
    }

    /// Do the steps on `/file` of an almost full volume, and lose one program
    /// operation, at each position. LittleFS moves the data of the damaged
    /// block to a new one. `Ok` must mean that the volume has all the data.
    /// Return the number of volumes where the steps returned `Ok`.
    fn check_growth_on_a_damaged_block(steps: &[Step], maximum_size: u32) -> usize {
        let path = Path::new("/file");
        let flags = Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None);
        let mut complete = 0;
        for free in 6..9 {
            for earlier in 0..10u8 {
                let start = || {
                    let device = FaultDevice::new(512 * 45);
                    FileSystem::format(device, options()).unwrap();
                    let fs = FileSystem::new(device, options()).unwrap();
                    fill(&fs, "/fill", free);
                    // These saves move the place where the scan starts.
                    for round in 0..earlier {
                        fs.save_file(
                            Path::new("/other"),
                            &attributes(PREVIOUS_USER),
                            &pattern(700, round),
                            false,
                        )
                        .unwrap();
                    }
                    device.reset_progs();
                    (device, fs)
                };
                for position in 1.. {
                    let (device, fs) = start();
                    device.lose_at(position);
                    let mut expected = Vec::new();
                    let mut flushed = [Vec::new()].to_vec();
                    let result = fs.operation(|native| {
                        native.file_max = maximum_size;
                        let mut file = File::lookup(native, path, flags)?;
                        let result = steps.iter().try_for_each(|&step| match step {
                            Step::Write(position, length) => {
                                let data = pattern(length, 91 + (position / 256) as u8);
                                let end = position + length;
                                expected.resize(expected.len().max(end), 0);
                                expected[position..end].copy_from_slice(&data);
                                flushed.push(expected.clone());
                                file.write(native, &data, position as Size).map(drop)
                            }
                            Step::Flush => file.flush(native),
                        });
                        let closed = file.close(native);
                        result.and(closed)
                    });
                    let lost = device.progs() >= position;
                    std::mem::forget(fs);

                    let case = format!(
                        "{steps:?}, {free} free, {earlier} saves, position {position}: {result:?}"
                    );
                    let fs = FileSystem::new(device, options()).unwrap();
                    let contents = fs
                        .operation(|native| {
                            let mut file = File::lookup(native, path, AccessFlags::Read.into())?;
                            let mut contents = alloc::vec![0; 2048];
                            let count = file.read(native, &mut contents, 0)?;
                            contents.truncate(count);
                            file.close(native).map(|()| contents)
                        })
                        .or_else(|error| match error {
                            // The creation of the file had no space.
                            io_error::Kind::NotFound if result.is_err() => Ok(Vec::new()),
                            _ => Err(error),
                        });
                    if result.is_ok() {
                        complete += 1;
                        assert!(contents == Ok(expected), "{case}");
                    } else {
                        assert!(flushed.contains(&contents.unwrap()), "{case}");
                    }
                    if earlier > 0 {
                        let other = read_back(&fs, Path::new("/other")).unwrap().0;
                        assert!(other == pattern(700, earlier - 1), "{case}");
                    }
                    std::mem::forget(fs);
                    if !lost {
                        break;
                    }
                }
            }
        }
        complete
    }

    #[test]
    fn growth_on_a_damaged_block_keeps_the_earlier_blocks() {
        use Step::{Flush, Write};

        // Three blocks of a file have space for 512, 508 and 504 bytes.
        let small = (0..15)
            .map(|index| Write(index * 100, 100))
            .collect::<Vec<_>>();
        let cases: [&[Step]; 8] = [
            &[Write(0, 1500)],
            &[Write(0, 512), Write(512, 508), Write(1020, 504)],
            &small,
            &[Write(0, 700), Flush, Write(700, 800)],
            &[Write(0, 1500), Write(600, 300)],
            &[Write(0, 300), Write(900, 600)],
            &[Write(0, 40), Write(40, 1460)],
            &[Write(0, 1020), Write(1020, 504), Flush, Write(1500, 24)],
        ];
        for steps in cases {
            // The last case ends at the maximum size.
            let complete = check_growth_on_a_damaged_block(steps, 1524);
            assert!(complete > 0, "{steps:?}");
        }
    }

    /// After a failed write, the handle can name a new block with the position
    /// of the block before. A flush through it returned `Ok` and the file was
    /// damaged. A read returned wrong data. The close reports data that a write
    /// accepted and that the volume did not get.
    #[test]
    fn handle_with_a_failed_write_refuses_each_use() {
        let path = Path::new("/file");
        let mut failures = 0;
        for (position, accepted) in (1..6).flat_map(|at| [(at, false), (at, true)]) {
            let device = FaultDevice::new(DEVICE_SIZE);
            FileSystem::format(device, options()).unwrap();
            let fs = FileSystem::new(device, options()).unwrap();
            let flushed = pattern(1020, 91);
            fs.operation(|native| {
                let flags = Flags::new(AccessFlags::READ_WRITE, Some(CreateFlags::Create), None);
                let mut file = File::lookup(native, path, flags)?;
                file.write(native, &flushed, 0)?;
                file.flush(native)?;
                if accepted {
                    file.write(native, &[0; 8], 0)?;
                }
                device.reset_progs();
                device.fail_at(position);
                let written = file.write(native, &pattern(504, 92), 1020);
                device.allow_all();
                if written.is_ok() {
                    return file.close(native);
                }
                failures += 1;
                let error = Err(io_error::Kind::InputOutput);
                let start = file_system::Position::Start(0);
                assert_eq!(file.read(native, &mut [0; 1020], 0), error);
                assert_eq!(
                    file.set_position(native, 0, &start),
                    Err(io_error::Kind::InputOutput)
                );
                assert_eq!(file.flush(native), Err(io_error::Kind::InputOutput));
                let mut size = Attributes::new().set_mask(AttributeFlags::Size);
                assert_eq!(
                    file.get_attributes(native, &mut size),
                    Err(io_error::Kind::InputOutput)
                );
                let closed = file.close(native);
                if accepted {
                    assert_eq!(closed, Err(io_error::Kind::InputOutput));
                }
                assert!(native.mlist.is_null());
                let mut contents = alloc::vec![0; 2048];
                let mut file = File::lookup(native, path, AccessFlags::Read.into())?;
                let count = file.read(native, &mut contents, 0)?;
                assert!(contents[..count] == flushed, "position {position}");
                file.close(native)
            })
            .unwrap();
            std::mem::forget(fs);
        }
        assert!(failures > 0);
    }

    /// The same check for the creation of a directory in the root.
    fn check_each_failed_operation_of_a_directory(read_faults: bool) {
        let path = Path::new("/directory");
        let new = || attributes(NEW_USER).set_kind(Kind::Directory);

        for saves in 0..12u8 {
            let (probe, fs) = prepare(saves);
            file_system::FileSystemOperations::create_directory(&fs, path, &new()).unwrap();
            let total = if read_faults {
                probe.reads()
            } else {
                probe.progs()
            };
            std::mem::forget(fs);

            for position in 1..=total {
                let (device, fs) = prepare(saves);
                if read_faults {
                    device.fail_read_at(position);
                } else {
                    device.fail_at(position);
                }
                let result = file_system::FileSystemOperations::create_directory(&fs, path, &new());
                device.allow_all();
                std::mem::forget(fs);

                let fs = FileSystem::new(device, moving_options()).unwrap();
                let stored = read_owner(path, &fs).map(|read| read.get_user().unwrap().as_u16());
                let case = format!("{saves} saves, position {position} of {total}: {result:?}");
                match (result, stored) {
                    (Ok(()), Ok(NEW_USER)) => {}
                    (Err(io_error::Kind::InvalidState), Ok(NEW_USER)) => {}
                    (Err(_), Err(io_error::Kind::NotFound)) => {}
                    (_, stored) => panic!("{case}, but the volume has {stored:?}"),
                }
                std::mem::forget(fs);
            }
        }
    }

    #[test]
    fn failed_operation_during_a_move_reports_the_state_of_a_new_directory() {
        check_each_failed_operation_of_a_directory(false);
        check_each_failed_operation_of_a_directory(true);
    }

    /// One failed device operation at each position of a save, while a
    /// directory, two readers and a writer are open, as a service has them.
    ///
    /// - The volume never stops: each later operation without a handle works.
    /// - The readers read their complete previous contents, also after later
    ///   saves used each free block.
    /// - The writer stores its data, or each of its operations returns
    ///   `InputOutput`. It never gets `Ok` for data that the volume does not
    ///   hold.
    /// - The directory lists its entries, or each of its operations returns
    ///   `InputOutput`, as for the root directory that a WebAssembly guest
    ///   keeps open. The paths below it then continue to work, and the
    ///   directory opens again.
    fn check_each_failed_operation_with_open_handles(fault: Fault) -> (usize, usize) {
        use file_system::{
            BaseOperations, Context, DirectoryOperations, FileSystemOperations,
            SynchronousOperations,
        };

        let directory = Path::new("/directory");
        let path = Path::new("/directory/file");
        let small_path = Path::new("/directory/small");
        let large_path = Path::new("/directory/large");
        let write_path = Path::new("/directory/write");
        let below_path = Path::new("/directory/below");
        let churn_path = Path::new("/churn");
        let small = pattern(40, 1);
        let large = pattern(700, 2);
        let new = pattern(41, 200);
        let (mut continued, mut detached) = (0, 0);

        for saves in [0u8, 1, 2, 3] {
            for position in 1.. {
                let device = FaultDevice::new(DEVICE_SIZE);
                FileSystem::format(device, moving_options()).unwrap();
                let fs = FileSystem::new(device, moving_options()).unwrap();
                let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
                FileSystemOperations::create_directory(&fs, directory, &kind).unwrap();
                for (file, contents) in [
                    (path, &small),
                    (small_path, &small),
                    (large_path, &large),
                    (write_path, &small),
                ] {
                    fs.save_file(file, &attributes(PREVIOUS_USER), contents, true)
                        .unwrap();
                }
                // Each count gives another phase of the directory moves.
                for round in 0..saves {
                    fs.save_file(path, &attributes(PREVIOUS_USER), &pattern(40, round), false)
                        .unwrap();
                }
                let previous = read_back(&fs, path).unwrap();

                let mut root = Context::new_empty();
                fs.lookup_directory(&mut root, directory).unwrap();
                assert!(DirectoryOperations::read(&fs, &mut root).unwrap().is_some());
                let mut small_reader = Context::new_empty();
                fs.lookup_file(&mut small_reader, small_path, AccessFlags::Read.into())
                    .unwrap();
                let mut large_reader = Context::new_empty();
                fs.lookup_file(&mut large_reader, large_path, AccessFlags::Read.into())
                    .unwrap();
                let mut writer = Context::new_empty();
                fs.lookup_file(&mut writer, write_path, AccessFlags::Write.into())
                    .unwrap();
                assert_eq!(fs.write_sync(&mut writer, &large, 0), Ok(large.len()));

                device.reset_reads();
                device.reset_progs();
                let erases = device.erases.load(Ordering::SeqCst);
                match fault {
                    Fault::Read => device.fail_read_at(position),
                    Fault::Program => device.fail_at(position),
                    Fault::Erase => device.fail_erase_at(erases + position),
                }
                let result = fs.save_file(path, &attributes(NEW_USER), &new, false);
                let count = match fault {
                    Fault::Read => device.reads(),
                    Fault::Program => device.progs(),
                    Fault::Erase => device.erases.load(Ordering::SeqCst) - erases,
                };
                device.allow_all();
                let finished = count < position;
                let case = format!("{fault:?} {position}, {saves} saves: {result:?}");

                // The volume works, and the result of the save matches it.
                let stored = read_back(&fs, path);
                match result {
                    Ok(()) => assert_eq!(stored, Some((new.clone(), NEW_USER)), "{case}"),
                    Err(io_error::Kind::InvalidState) => {}
                    Err(_) => assert_eq!(stored, Some(previous.clone()), "{case}"),
                }
                // Later saves use each free block of the volume.
                for round in 0..90 {
                    fs.save_file(
                        churn_path,
                        &attributes(NEW_USER),
                        &pattern(600, round),
                        false,
                    )
                    .unwrap_or_else(|error| panic!("{case}: later save {round}: {error:?}"));
                }

                let mut contents = [0u8; 1024];
                assert_eq!(
                    fs.read_sync(&mut small_reader, &mut contents, 0),
                    Ok(small.len()),
                    "{case}"
                );
                assert_eq!(contents[..small.len()], small[..], "{case}");
                assert_eq!(
                    fs.read_sync(&mut large_reader, &mut contents, 0),
                    Ok(large.len()),
                    "{case}"
                );
                assert_eq!(contents[..large.len()], large[..], "{case}");
                BaseOperations::close(&fs, &mut small_reader).unwrap();
                BaseOperations::close(&fs, &mut large_reader).unwrap();

                let written = fs.write_sync(&mut writer, &small, large.len() as Size);
                let flushed = fs.flush_sync(&mut writer);
                let closed = BaseOperations::close(&fs, &mut writer);
                let lost = io_error::Kind::InputOutput;
                let writer_stored = match (written, flushed, closed) {
                    (Ok(_), Ok(()), Ok(())) => true,
                    (Err(written), Err(flushed), Err(closed)) => {
                        assert_eq!((written, flushed, closed), (lost, lost, lost), "{case}");
                        false
                    }
                    other => panic!("{case}: the writer got {other:?}"),
                };
                if writer_stored {
                    continued += 1;
                } else {
                    detached += 1;
                    assert!(!finished, "{case}");
                }

                if !writer_stored {
                    let failed = Err(io_error::Kind::InputOutput);
                    assert_eq!(
                        DirectoryOperations::rewind(&fs, &mut root),
                        failed,
                        "{case}"
                    );
                    assert_eq!(
                        DirectoryOperations::read(&fs, &mut root).map(|_| ()),
                        failed,
                        "{case}"
                    );
                    assert_eq!(
                        read_back(&fs, small_path),
                        Some((small.clone(), PREVIOUS_USER))
                    );
                    fs.save_file(below_path, &attributes(NEW_USER), &small, false)
                        .unwrap();
                    FileSystemOperations::remove(&fs, below_path).unwrap();
                    DirectoryOperations::close(&fs, &mut root).unwrap();
                    fs.lookup_directory(&mut root, directory).unwrap();
                }
                DirectoryOperations::rewind(&fs, &mut root).unwrap();
                let mut names = 0;
                while DirectoryOperations::read(&fs, &mut root).unwrap().is_some() {
                    names += 1;
                }
                // The four files, and `.` and `..` when the driver gives them.
                assert!((4..=6).contains(&names), "{case}: {names} entries");
                DirectoryOperations::close(&fs, &mut root).unwrap();
                std::mem::forget(fs);

                // A new mount shows the same state.
                let fs = FileSystem::new(device, moving_options()).unwrap();
                assert_eq!(read_back(&fs, path), stored, "{case}");
                assert_eq!(
                    read_back(&fs, churn_path),
                    Some((pattern(600, 89), NEW_USER)),
                    "{case}"
                );
                let mut expected = large.clone();
                expected.extend_from_slice(&small);
                let write_contents = fs
                    .operation(|native| {
                        let mut file = File::lookup(native, write_path, AccessFlags::Read.into())?;
                        let mut contents = alloc::vec![0u8; 1024];
                        let count = file.read(native, &mut contents, 0)?;
                        contents.truncate(count);
                        file.close(native)?;
                        Ok(contents)
                    })
                    .unwrap();
                if writer_stored {
                    assert_eq!(write_contents, expected, "{case}");
                } else {
                    assert_eq!(write_contents, small, "{case}");
                }
                std::mem::forget(fs);
                if finished {
                    break;
                }
            }
        }
        (continued, detached)
    }

    #[derive(Clone, Copy, Debug)]
    enum Fault {
        Read,
        Program,
        Erase,
    }

    #[test]
    fn failed_read_during_a_save_with_open_handles() {
        let (continued, detached) = check_each_failed_operation_with_open_handles(Fault::Read);
        // An error of the lookup lets the mount continue. An error during the
        // commit replaces it.
        assert!(continued > 0 && detached > 0, "{continued} {detached}");
    }

    #[test]
    fn failed_program_during_a_save_with_open_handles() {
        let (_, detached) = check_each_failed_operation_with_open_handles(Fault::Program);
        assert!(detached > 0);
    }

    #[test]
    fn failed_erase_during_a_save_with_open_handles() {
        let (_, detached) = check_each_failed_operation_with_open_handles(Fault::Erase);
        assert!(detached > 0);
    }

    /// An error during the commit of a save: the next operation replaces the
    /// mount.
    fn replace_the_mount(device: &FaultDevice, fs: &FileSystem) {
        device.reset_progs();
        device.fail_at(1);
        let result = fs.save_file(Path::new("/fault"), &attributes(NEW_USER), &[1; 8], false);
        device.allow_all();
        assert_eq!(result, Err(io_error::Kind::InputOutput));
        read_owner(Path::new("/"), fs).unwrap();
    }

    fn later_saves(fs: &FileSystem, case: &str) {
        for round in 0..120 {
            fs.save_file(
                Path::new("/churn"),
                &attributes(NEW_USER),
                &pattern(600, round),
                false,
            )
            .unwrap_or_else(|error| panic!("{case}: later save {round}: {error:?}"));
        }
    }

    /// A reader of a removed file moves to a new mount. The scan for free
    /// blocks keeps its blocks, and the saves continue: also after the close
    /// of another removed file that had the same entry number.
    #[test]
    fn moved_reader_of_a_removed_file_does_not_stop_the_saves() {
        use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

        for blocks in [2, 6, 8] {
            let case = format!("{blocks} blocks");
            let device = FaultDevice::new(DEVICE_SIZE);
            let fs = format_and_mount(device);
            let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
            for directory in ["/first", "/second"] {
                FileSystemOperations::create_directory(&fs, Path::new(directory), &kind).unwrap();
                for name in ["a", "b", "c"] {
                    let path = format!("{directory}/{name}");
                    fs.save_file(
                        Path::new(&path),
                        &attributes(PREVIOUS_USER),
                        &pattern(blocks * 500, 3),
                        true,
                    )
                    .unwrap();
                }
            }
            let mut readers = ["/first/a", "/first/b", "/first/c"].map(|path| {
                let mut reader = Context::new_empty();
                fs.lookup_file(&mut reader, Path::new(path), AccessFlags::Read.into())
                    .unwrap();
                FileSystemOperations::remove(&fs, Path::new(path)).unwrap();
                reader
            });
            later_saves(&fs, &case);
            replace_the_mount(device, &fs);
            later_saves(&fs, &case);

            // Each close synchronizes a removed file that never moved.
            for path in ["/second/c", "/second/b", "/second/a"] {
                let mut writer = Context::new_empty();
                fs.lookup_file(&mut writer, Path::new(path), AccessFlags::Write.into())
                    .unwrap();
                FileSystemOperations::remove(&fs, Path::new(path)).unwrap();
                BaseOperations::close(&fs, &mut writer).unwrap();
            }
            later_saves(&fs, &case);
            // The close of one moved reader does not mark the others.
            for reader in &mut readers {
                fs.flush_sync(reader).unwrap();
                BaseOperations::close(&fs, reader).unwrap();
                later_saves(&fs, &case);
            }
            std::mem::forget(fs);
        }
    }

    /// A file that is removed while it is open keeps its blocks until it closes
    /// (xila-project/core#1634). Later saves do not change what it reads, and
    /// the close of another removed file with the same entry number does not
    /// stop them. The blocks are free again after the close.
    #[test]
    fn open_file_keeps_its_contents_after_its_removal() {
        use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

        for (blocks, access) in [
            (6, AccessFlags::Read),
            (8, AccessFlags::Read),
            (8, AccessFlags::READ_WRITE),
        ] {
            let case = format!("{blocks} blocks, {access:?}");
            let contents = pattern(blocks * 500, 3);
            let device = FaultDevice::new(DEVICE_SIZE);
            let fs = format_and_mount(device);
            let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
            let paths = [Path::new("/first/a"), Path::new("/second/a")];
            for (directory, path) in ["/first", "/second"].into_iter().zip(paths) {
                FileSystemOperations::create_directory(&fs, Path::new(directory), &kind).unwrap();
                fs.save_file(path, &attributes(PREVIOUS_USER), &contents, true)
                    .unwrap();
            }
            let [mut file, mut other] = paths.map(|path| {
                let mut context = Context::new_empty();
                let flags = if path == paths[0] {
                    access
                } else {
                    AccessFlags::Write
                };
                fs.lookup_file(&mut context, path, flags.into()).unwrap();
                FileSystemOperations::remove(&fs, path).unwrap();
                context
            });
            later_saves(&fs, &case);
            // The other removed file has the entry number of the first one.
            BaseOperations::close(&fs, &mut other).unwrap();
            fs.flush_sync(&mut file).unwrap();
            later_saves(&fs, &case);

            let mut read = alloc::vec![0u8; contents.len() + 1];
            assert_eq!(
                fs.read_sync(&mut file, &mut read, 0),
                Ok(contents.len()),
                "{case}"
            );
            assert!(read[..contents.len()] == contents[..], "{case}");
            let used = || {
                fs.operation(|native| Ok(unsafe { crate::littlefs::lfs_fs_size(native) }))
                    .unwrap()
            };
            let open = used();
            BaseOperations::close(&fs, &mut file).unwrap();
            assert!(open - used() >= blocks as i32, "{case}");
            later_saves(&fs, &case);
            std::mem::forget(fs);
        }
    }

    /// A program that only reads a file does not change it. The programs that
    /// write the file continue. A handle with old contents stays refused.
    #[test]
    fn close_of_a_reader_does_not_stop_a_writer() {
        use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

        let (_, fs) = prepare(0);
        let open = |flags: AccessFlags| {
            let mut file = Context::new_empty();
            fs.lookup_file(&mut file, Path::new("/file"), flags.into())
                .unwrap();
            file
        };
        let close = |mut file| BaseOperations::close(&fs, &mut file).unwrap();
        let [mut writer, mut old] = [AccessFlags::READ_WRITE; 2].map(open);
        for position in [0, 40] {
            assert_eq!(fs.write_sync(&mut writer, &[3; 40], position), Ok(40));
            close(open(AccessFlags::Read));
            close(open(AccessFlags::READ_WRITE));
        }
        assert_eq!(fs.flush_sync(&mut writer), Ok(()));
        close(writer);
        assert_eq!(fs.flush_sync(&mut old), Ok(()));
        assert_eq!(
            fs.write_sync(&mut old, &[4; 40], 0),
            Err(io_error::Kind::ResourceBusy)
        );
        close(old);
        let stored = read_back(&fs, Path::new("/file")).unwrap().0;
        assert_eq!(stored, [3; 80].to_vec());
        std::mem::forget(fs);
    }

    /// A change of the owner or of the time through a handle does not change the
    /// data. The other handles continue. A change with data stops them.
    #[test]
    fn attribute_change_does_not_stop_a_writer() {
        use file_system::{
            AttributeOperations, BaseOperations, Context, FileSystemOperations,
            SynchronousOperations,
        };

        let (device, fs) = prepare(0);
        let open = |create| {
            let mut file = Context::new_empty();
            let flags = Flags::new(AccessFlags::READ_WRITE, create, None);
            fs.lookup_file(&mut file, Path::new("/file"), flags)
                .unwrap();
            file
        };
        let owner = Attributes::new().set_user(UserIdentifier::new(77));
        let time = Attributes::new().set_modification(Time::new(9_000));
        let [mut writer, mut other] = [None; 2].map(open);
        for (position, change) in [&owner, &time, &owner].into_iter().enumerate() {
            let position = position as Size * 40;
            assert_eq!(fs.write_sync(&mut writer, &[5; 40], position), Ok(40));
            AttributeOperations::set_attributes(&fs, &mut other, change).unwrap();
        }
        // An open that can create the file, but finds it, changes nothing.
        let mut unchanged = open(Some(CreateFlags::Create));
        BaseOperations::close(&fs, &mut unchanged).unwrap();
        assert_eq!(fs.write_sync(&mut writer, &[5; 40], 120), Ok(40));
        assert_eq!(fs.flush_sync(&mut writer), Ok(()));
        assert_eq!(
            AttributeOperations::set_attributes(&fs, &mut other, &owner),
            Err(io_error::Kind::ResourceBusy)
        );
        // This change has data.
        let mut other_writer = open(None);
        let size = Attributes::new().set_size(10);
        AttributeOperations::set_attributes(&fs, &mut other_writer, &size).unwrap();
        assert_eq!(
            fs.write_sync(&mut writer, &[5; 40], 0),
            Err(io_error::Kind::ResourceBusy)
        );
        for mut file in [writer, other, other_writer] {
            BaseOperations::close(&fs, &mut file).unwrap();
        }
        std::mem::forget(fs);

        let fs = FileSystem::new(device, options()).unwrap();
        let stored = read_back(&fs, Path::new("/file")).unwrap().0;
        assert_eq!(stored, [5; 10].to_vec());
        let stored = read_owner(Path::new("/file"), &fs).unwrap();
        assert_eq!(stored.get_user(), Some(&UserIdentifier::new(77)));
        std::mem::forget(fs);
    }

    /// After a failed write, a second write through the same handle is refused:
    /// LittleFS would return success for a damaged file
    /// (xila-project/core#1596). The file keeps the contents of its last flush.
    #[test]
    fn write_after_a_failed_write_is_refused() {
        use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

        let path = Path::new("/file");
        let other = Path::new("/other");
        let stored = pattern(512, 1);
        let more = pattern(400, 2);
        let refused = Err(io_error::Kind::InputOutput);
        // One failed program operation, then a volume without a free block.
        let mut failures = 0;
        for program in 0..=4 {
            let case = format!("program {program}");
            let device = FaultDevice::new(DEVICE_SIZE);
            let fs = format_and_mount(device);
            fs.save_file(path, &attributes(PREVIOUS_USER), &stored, true)
                .unwrap();
            fs.save_file(other, &attributes(PREVIOUS_USER), &pattern(4000, 3), true)
                .unwrap();
            let mut file = Context::new_empty();
            fs.lookup_file(&mut file, path, AccessFlags::READ_WRITE.into())
                .unwrap();
            let failed = if program == 0 {
                let mut position = stored.len();
                loop {
                    match fs.write_sync(&mut file, &more, position as Size) {
                        Ok(count) => position += count,
                        Err(error) => break Err(error),
                    }
                }
            } else {
                device.reset_progs();
                device.fail_at(program);
                let result = fs.write_sync(&mut file, &more, stored.len() as Size);
                device.allow_all();
                result
            };
            if program == 0 {
                assert_eq!(failed, Err(io_error::Kind::NoSpace));
                FileSystemOperations::remove(&fs, other).unwrap();
            }
            if failed.is_err() {
                failures += 1;
                assert_eq!(
                    fs.write_sync(&mut file, &more, stored.len() as Size),
                    refused,
                    "{case}"
                );
                let _ = BaseOperations::close(&fs, &mut file);
                assert_eq!(
                    read_back(&fs, path),
                    Some((stored.clone(), PREVIOUS_USER)),
                    "{case}"
                );
            } else {
                BaseOperations::close(&fs, &mut file).unwrap();
            }
            std::mem::forget(fs);
        }
        assert!(failures >= 2, "{failures}");
    }

    /// A handle whose file another handle changed holds old contents. A write
    /// through it is refused, and a flush does not release the blocks that it
    /// reads (xila-project/core#1577).
    #[test]
    fn write_through_an_old_handle_is_refused() {
        use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

        let path = Path::new("/file");
        let (previous, new) = (pattern(900, 1), pattern(900, 2));
        let fs = format_and_mount(FaultDevice::new(DEVICE_SIZE));
        fs.save_file(path, &attributes(PREVIOUS_USER), &previous, true)
            .unwrap();
        let [mut old, mut other] = [(); 2].map(|_| {
            let mut context = Context::new_empty();
            fs.lookup_file(&mut context, path, AccessFlags::READ_WRITE.into())
                .unwrap();
            context
        });
        assert_eq!(fs.write_sync(&mut other, &new, 0), Ok(new.len()));
        BaseOperations::close(&fs, &mut other).unwrap();

        assert_eq!(
            fs.write_sync(&mut old, &[1; 10], 0),
            Err(io_error::Kind::ResourceBusy)
        );
        fs.flush_sync(&mut old).unwrap();
        later_saves(&fs, "old handle");
        let mut contents = [0u8; 1024];
        assert_eq!(fs.read_sync(&mut old, &mut contents, 0), Ok(previous.len()));
        assert!(contents[..previous.len()] == previous[..]);
        BaseOperations::close(&fs, &mut old).unwrap();
        assert_eq!(read_back(&fs, path), Some((new, PREVIOUS_USER)));
        std::mem::forget(fs);
    }

    /// A flush of a file without write access must not release the blocks that
    /// the file reads: before and after a replacement of the mount.
    #[test]
    fn flush_of_a_reader_keeps_its_contents() {
        use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

        let path = Path::new("/file");
        let previous = pattern(700, 1);
        let device = FaultDevice::new(DEVICE_SIZE);
        let fs = format_and_mount(device);
        fs.save_file(path, &attributes(PREVIOUS_USER), &previous, true)
            .unwrap();
        let mut reader = Context::new_empty();
        fs.lookup_file(&mut reader, path, AccessFlags::Read.into())
            .unwrap();
        fs.save_file(path, &attributes(NEW_USER), &pattern(900, 2), false)
            .unwrap();
        for replace in [false, true] {
            if replace {
                replace_the_mount(device, &fs);
            }
            fs.flush_sync(&mut reader).unwrap();
            later_saves(&fs, "flush");
            let mut contents = [0u8; 1024];
            assert_eq!(
                fs.read_sync(&mut reader, &mut contents, 0),
                Ok(previous.len())
            );
            assert_eq!(contents[..previous.len()], previous[..], "{replace}");
        }
        BaseOperations::close(&fs, &mut reader).unwrap();
        std::mem::forget(fs);
    }

    /// A directory with two damaged blocks. A creation in it fails before the
    /// commit, so the other directories continue to work, with and without an
    /// open handle. A new mount of this volume would fail.
    #[test]
    fn creation_in_a_damaged_directory_does_not_stop_the_volume() {
        use file_system::{
            Context, DirectoryOperations, FileSystemOperations, SynchronousOperations,
        };

        for open in [false, true] {
            let device = FaultDevice::new(DEVICE_SIZE);
            let fs = format_and_mount(device);
            let kind = attributes(PREVIOUS_USER).set_kind(Kind::Directory);
            for path in ["/good", "/bad"] {
                FileSystemOperations::create_directory(&fs, Path::new(path), &kind).unwrap();
            }
            let pair = fs
                .operation(|native| {
                    let mut opened = crate::littlefs::lfs_dir_t::default();
                    unsafe {
                        assert_eq!(
                            crate::littlefs::lfs_dir_open(native, &mut opened, c"/bad".as_ptr()),
                            0
                        );
                        crate::littlefs::lfs_dir_close(native, &mut opened);
                    }
                    Ok(opened.m.pair)
                })
                .unwrap();
            for block in pair {
                SynchronousOperations::write_sync(
                    &device.inner,
                    &mut Context::new_empty(),
                    &[0x5a; 512],
                    block as Size * 512,
                )
                .unwrap();
            }
            let mut root = Context::new_empty();
            if open {
                fs.lookup_directory(&mut root, Path::new("/")).unwrap();
            }

            let created = fs.save_file(
                Path::new("/bad/file"),
                &attributes(NEW_USER),
                &pattern(40, 1),
                true,
            );
            assert!(created.is_err(), "open {open}");
            read_owner(Path::new("/good"), &fs).unwrap();
            fs.save_file(
                Path::new("/good/file"),
                &attributes(NEW_USER),
                &pattern(40, 1),
                true,
            )
            .unwrap();
            if open {
                DirectoryOperations::close(&fs, &mut root).unwrap();
            }
            std::mem::forget(fs);
        }
    }

    /// A power loss at each program operation, while the root fills, splits
    /// and moves: each earlier file is complete, and the file of the save is
    /// absent or complete.
    #[test]
    fn power_loss_during_a_save_that_moves_or_splits_a_directory() {
        const FILES: u8 = 14;
        let name = |index: u8| format!("/record{index}");
        let build = |count: u8| {
            let device = FaultDevice::new(DEVICE_SIZE);
            FileSystem::format(device, moving_options()).unwrap();
            let fs = FileSystem::new(device, moving_options()).unwrap();
            for index in 0..count {
                fs.save_file(
                    Path::new(&name(index)),
                    &attributes(PREVIOUS_USER),
                    &pattern(40, index),
                    true,
                )
                .unwrap();
            }
            device.reset_progs();
            (device, fs)
        };
        let mut largest = 0;

        for count in 0..FILES {
            // The next save creates a file, or replaces the oldest one.
            for replace in [false, true] {
                if replace && count == 0 {
                    continue;
                }
                let target = if replace { 0 } else { count };
                let path = name(target);
                let path = Path::new(&path);
                let new = pattern(50, 99);

                let (probe, fs) = build(count);
                fs.save_file(path, &attributes(NEW_USER), &new, false)
                    .unwrap();
                let total = probe.progs();
                largest = largest.max(total);
                std::mem::forget(fs);

                for torn in [false, true] {
                    for position in (torn as usize)..total {
                        let (device, fs) = build(count);
                        if torn {
                            device.torn_at(position);
                        } else {
                            device.fail_after(position);
                        }
                        let _ = fs.save_file(path, &attributes(NEW_USER), &new, false);
                        std::mem::forget(fs);

                        device.allow_all();
                        let fs = FileSystem::new(device, moving_options()).unwrap();
                        let case = format!(
                            "{count} files, replace {replace}, torn {torn}, position {position}"
                        );
                        for index in 0..count {
                            let stored = read_back(&fs, Path::new(&name(index)));
                            let previous = Some((pattern(40, index), PREVIOUS_USER));
                            if index == target {
                                assert!(
                                    stored == previous || stored == Some((new.clone(), NEW_USER)),
                                    "{case}: {stored:?}"
                                );
                            } else {
                                assert_eq!(stored, previous, "{case}: file {index}");
                            }
                        }
                        if !replace {
                            let stored = read_back(&fs, path);
                            assert!(
                                stored.is_none() || stored == Some((new.clone(), NEW_USER)),
                                "{case}: {stored:?}"
                            );
                        }
                        std::mem::forget(fs);
                    }
                }
            }
        }
        // A commit in place is one program operation. A commit that splits or
        // moves the directory writes other blocks first.
        assert!(largest >= 3, "no save moved or split the directory");
    }
}

#[test]
fn format_and_mount_release_allocations_on_completion_and_error() {
    use testing_support::MemoryManager;

    let device = FaultDevice::new(DEVICE_SIZE);
    let options = options();
    let without_leaks = |operation: &mut dyn FnMut()| {
        let before = MemoryManager::thread_allocations();
        operation();
        assert_eq!(
            MemoryManager::thread_allocations()
                .since(before)
                .net_bytes(),
            0
        );
    };

    without_leaks(&mut || {
        for _ in 0..3 {
            FileSystem::format(device, options).unwrap();
        }
    });

    device.reset_progs();
    device.fail_at(1);
    without_leaks(&mut || {
        assert_eq!(
            FileSystem::format(device, options),
            Err(io_error::Kind::InputOutput)
        );
    });
    device.allow_all();
    FileSystem::format(device, options).unwrap();

    device.reset_reads();
    device.fail_read_at(1);
    without_leaks(&mut || {
        assert_eq!(
            FileSystem::new(device, options).map(drop),
            Err(io_error::Kind::InputOutput)
        );
    });
    device.allow_all();

    // Format does not write the root attribute. Fail the first program
    // operation after mount, when the wrapper sets that attribute.
    device.reset_progs();
    device.fail_at(1);
    without_leaks(&mut || {
        assert_eq!(
            FileSystem::new(device, options).map(drop),
            Err(io_error::Kind::InputOutput)
        );
    });
    assert_eq!(device.progs(), 1);
    device.allow_all();

    let configuration = crate::Configuration::new(
        device,
        device.get_block_size().unwrap(),
        device.get_block_count().unwrap().try_into().unwrap(),
        options,
    )
    .unwrap();
    device.reset_reads();
    let mut native = crate::littlefs::lfs_t::default();
    unsafe {
        crate::convert_result(crate::littlefs::lfs_mount(
            &mut native,
            configuration.as_raw(),
        ))
        .unwrap();
        crate::convert_result(crate::littlefs::lfs_unmount(&mut native)).unwrap();
    }
    // Fail the first read after mount, during the root attribute check.
    let mount_reads = device.reads();
    device.reset_reads();
    device.fail_read_at(mount_reads + 1);
    without_leaks(&mut || {
        assert_eq!(
            FileSystem::new(device, options).map(drop),
            Err(io_error::Kind::InputOutput)
        );
    });
    device.allow_all();

    without_leaks(&mut || {
        let file_system = FileSystem::new(device, options).unwrap();
        file_system.unmount().unwrap();
        drop(FileSystem::new(device, options).unwrap());
    });
}

/// A rename can remove the last entry of a metadata pair in the same commit in
/// which wear levelling moves the target directory. LittleFS must then also
/// remove the empty pair from its list (xila-project/core#1576).
mod rename_empties_pair {
    use super::*;
    use alloc::string::String;
    use alloc::vec::Vec;
    use file_system::FileSystemOperations;

    fn mount(device: &'static FaultDevice, block_cycles: u16) -> FileSystem {
        FileSystem::new(device, options().set_block_cycles(block_cycles)).unwrap()
    }

    /// The pair of the last directory comes first in the list of LittleFS.
    fn volume(block_cycles: u16) -> (&'static FaultDevice, FileSystem) {
        let device = FaultDevice::new(DEVICE_SIZE);
        FileSystem::format(device, options()).unwrap();
        let fs = mount(device, block_cycles);
        for directory in ["/target", "/source"] {
            FileSystemOperations::create_directory(
                &fs,
                Path::new(directory),
                &creation_attributes().set_kind(Kind::Directory),
            )
            .unwrap();
        }
        (device, fs)
    }

    fn write(fs: &FileSystem, path: &str, value: u8) {
        let path = Path::new(path);
        FileSystemOperations::create_file(fs, path, &creation_attributes()).unwrap();
        fs.operation(|native| {
            let mut file = File::lookup(native, path, AccessFlags::READ_WRITE.into())?;
            file.write(native, &[value; 100], 0)?;
            file.close(native)
        })
        .unwrap();
    }

    fn contains(fs: &FileSystem, path: &str, value: u8) -> bool {
        let mut data = [0; 101];
        let count = fs.operation(|native| {
            let mut file = File::lookup(native, Path::new(path), AccessFlags::Read.into())?;
            let count = file.read(native, &mut data, 0)?;
            file.close(native)?;
            Ok(count)
        });
        count == Ok(100) && data[..100].iter().all(|byte| *byte == value)
    }

    #[test]
    fn saves_through_a_staging_directory_complete() {
        for block_cycles in [1, 20] {
            let (device, fs) = volume(block_cycles);
            for save in 0..400 {
                write(&fs, "/source/file", save as u8);
                fs.rename(Path::new("/source/file"), Path::new("/target/file"))
                    .unwrap();
                assert!(contains(&fs, "/target/file", save as u8), "save {save}");
                fs.remove(Path::new("/target/file")).unwrap();
            }
            drop(fs);
            let fs = mount(device, block_cycles);
            fs.remove(Path::new("/source")).unwrap();
            fs.remove(Path::new("/target")).unwrap();
        }
    }

    /// With many files, the source directory has more than one pair, and the
    /// last pair holds one file only. An empty pair that stays in the
    /// directory makes its removal fail.
    #[test]
    fn the_emptied_directory_can_be_removed() {
        for file_count in 1..=9 {
            for commits in 0..16 {
                let case = alloc::format!("{file_count} files, {commits} commits");
                let (device, fs) = volume(1);
                write(&fs, "/target/other", 99);
                let files: Vec<String> = (0..file_count)
                    .map(|index| alloc::format!("a_long_name_of_a_file_{index}"))
                    .collect();
                for (index, file) in files.iter().enumerate() {
                    write(&fs, &alloc::format!("/source/{file}"), index as u8);
                }
                // Bring the target directory nearer to its next move.
                for _ in 0..commits {
                    FileSystemOperations::set_attributes(
                        &fs,
                        Path::new("/target/other"),
                        &Attributes::new().set_permissions(Permissions::ALL_READ_WRITE),
                    )
                    .unwrap();
                }
                for file in files.iter().rev() {
                    fs.rename(
                        Path::new(&alloc::format!("/source/{file}")),
                        Path::new(&alloc::format!("/target/{file}")),
                    )
                    .unwrap();
                }
                drop(fs);

                let fs = mount(device, 1);
                assert!(contains(&fs, "/target/other", 99), "{case}");
                for (index, file) in files.iter().enumerate() {
                    let path = alloc::format!("/target/{file}");
                    assert!(contains(&fs, &path, index as u8), "{case}, {path}");
                }
                assert_eq!(fs.remove(Path::new("/source")), Ok(()), "{case}");
            }
        }
    }
}

/// A removed file that is still open has no entry. Its data must not reach the
/// entry of another file (xila-project/core#1659).
#[test]
fn removed_open_file_changes_no_other_file() {
    use file_system::{BaseOperations, Context, FileSystemOperations, SynchronousOperations};

    // The files need more than one metadata pair.
    const COUNT: u8 = 12;
    let open = |fs: &FileSystem, path: &str, create| {
        let mut file = Context::new_empty();
        let flags = Flags::new(AccessFlags::READ_WRITE, create, None);
        fs.lookup_file(&mut file, Path::new(path), flags).unwrap();
        file
    };
    let name = |index: u8| alloc::format!("/file_{index:02}");
    for victim in 0..COUNT {
        for replace in [false, true] {
            let device = FaultDevice::new(DEVICE_SIZE);
            let fs = format_and_mount(device);
            for index in 0..=COUNT {
                let mut file = open(&fs, &name(index), Some(CreateFlags::Create));
                assert_eq!(fs.write_sync(&mut file, &[index; 20], 0), Ok(20));
                fs.close(&mut file).unwrap();
            }

            let path = name(victim);
            let mut file = open(&fs, &path, None);
            assert_eq!(fs.write_sync(&mut file, &[0xEE; 20], 0), Ok(20));
            if replace {
                fs.rename(Path::new(&name(COUNT)), Path::new(&path))
            } else {
                FileSystemOperations::remove(&fs, Path::new(&path))
            }
            .unwrap();
            assert_eq!(fs.flush_sync(&mut file), Ok(()));
            assert_eq!(fs.write_sync(&mut file, &[0xDD; 20], 0), Ok(20));
            fs.close(&mut file).unwrap();

            drop(fs);
            let fs = FileSystem::new(device, options()).unwrap();
            for index in 0..COUNT {
                if index == victim && !replace {
                    continue;
                }
                let value = if index == victim { COUNT } else { index };
                let mut data = [0; 21];
                let mut file = open(&fs, &name(index), None);
                assert_eq!(fs.read_sync(&mut file, &mut data, 0), Ok(20));
                fs.close(&mut file).unwrap();
                assert_eq!(data[..20], [value; 20], "{path}, {replace}, file {index}");
            }
        }
    }
}
