extern crate std;
use super::*;
use crate::{
    directory::{path_input, relative_path, validate_rights},
    file::open_flags,
    metadata::kind_value,
    process::identifier,
    startup::enter,
};
use alloc::{boxed::Box, vec, vec::Vec};
use core::ptr::{self, NonNull};
use file_system::{AccessFlags, CreateFlags, StateFlags};
testing_support::instantiate_global_allocator!();
#[test]
fn generated_header_and_sdk() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = std::path::Path::new(env!("OUT_DIR"));
    for (generated, committed) in [
        ("application.h", "include/xila/application.h"),
        ("stubs.h", "sdk/stubs.h"),
        ("stubs.c", "sdk/stubs.c"),
        // This snapshot pins both the symbol names and the slot order.
        ("slots.tsv", "sdk/slots.tsv"),
        ("bindings.rs", "sdk/rust/xila-sys/src/bindings.rs"),
    ] {
        let generated = std::fs::read(out.join(generated)).unwrap();
        let committed = root.join(committed);
        if std::env::var_os("XILA_UPDATE_HEADER").is_some() {
            std::fs::write(&committed, &generated).unwrap();
        }
        assert!(
            std::fs::read(&committed).unwrap() == generated,
            "{} is stale; regenerate with XILA_UPDATE_HEADER=1",
            committed.display()
        );
    }
}

#[cfg(not(feature = "graphics"))]
#[test]
fn disabled_graphics_keeps_its_slot() {
    assert_eq!(
        unsafe {
            (XILA_SYSTEM_TABLE.graphics_call)(ptr::null(), 0, ptr::null(), 0, ptr::null_mut())
        },
        Status::Unsupported
    );
}

#[cfg(not(feature = "volume_statistics"))]
#[test]
fn disabled_volume_statistics_keeps_its_slots() {
    let mut output = VolumeStatistics::default();
    assert_eq!(
        unsafe { (XILA_SYSTEM_TABLE.file_get_volume_statistics)(ptr::null_mut(), &mut output) },
        Status::Unsupported
    );
    assert_eq!(output, VolumeStatistics::default());
}

#[test]
fn memory_statistics_follow_an_allocation() {
    const BLOCK: usize = 64 << 20;
    #[repr(C)]
    struct Longer {
        statistics: MemoryStatistics,
        tail: u64,
    }
    let read = |size: usize| {
        let mut output = Longer {
            statistics: MemoryStatistics {
                size: size as u32,
                ..MemoryStatistics::default()
            },
            tail: 7,
        };
        // SAFETY: the output is live and at least as large as each accepted size.
        let status = unsafe { (XILA_SYSTEM_TABLE.memory_statistics)((&raw mut output).cast()) };
        assert_eq!(output.tail, 7);
        (status, output.statistics)
    };
    let size = size_of::<MemoryStatistics>();
    let (status, before) = read(size);
    assert_eq!(status, Status::Ok);
    assert_eq!(before.size as usize, size);
    assert!(0 < before.free_size && before.free_size < before.total_size);

    // The block is larger than what the other tests allocate at the same time.
    let block = Vec::<u8>::with_capacity(BLOCK);
    // A program for a later version declares a longer structure.
    let (status, during) = read(size_of::<Longer>());
    drop(core::hint::black_box(block));
    assert_eq!(status, Status::Ok);
    assert_eq!(during.size as usize, size);
    assert!(during.free_size < before.free_size - BLOCK / 2);

    let (status, short) = read(size - 1);
    assert_eq!(status, Status::InvalidArgument);
    assert_eq!((short.total_size, short.free_size), (0, 0));
    assert_eq!(
        unsafe { (XILA_SYSTEM_TABLE.memory_statistics)(ptr::null_mut()) },
        Status::InvalidArgument
    );
}

#[cfg(not(feature = "network"))]
#[test]
fn disabled_network_keeps_its_slots() {
    assert_eq!(
        unsafe { (XILA_SYSTEM_TABLE.network_close)(ptr::null_mut()) },
        Status::Unsupported
    );
    assert_eq!(
        XILA_SYSTEM_TABLE.size as usize,
        core::mem::size_of::<XilaSystemTable>()
    );
}
#[test]
fn validation() {
    for path in ["/absolute", "x\0y", "", ".", "./", "./.", "//"] {
        assert_eq!(relative_path(path, true), Err(Status::InvalidArgument));
    }
    for path in ["", ".", "./", "..", "a/../b", "./a//./b/"] {
        assert_eq!(relative_path(path, false).unwrap().as_str(), path);
    }
    assert_eq!(validate_rights(4), Err(Status::InvalidArgument));
    for flags in [0, 8, 9, 128, u32::MAX, 1 | 16, 1 | 32] {
        assert_eq!(open_flags(flags, 3), Err(Status::InvalidArgument));
    }
    assert_eq!(open_flags(1, 2), Err(Status::PermissionDenied));
    for flags in [2, 5, 2 | 16, 2 | 32] {
        assert_eq!(open_flags(flags, 1), Err(Status::PermissionDenied));
    }
    let flags = open_flags(127, 3).unwrap();
    assert_eq!(flags.get_access(), AccessFlags::READ_WRITE);
    assert_eq!(flags.get_create(), CreateFlags::all());
    assert_eq!(
        flags.get_state(),
        StateFlags::Append | StateFlags::NonBlocking
    );
    let flags = open_flags(XILA_OPEN_READ, 1).unwrap();
    assert_eq!(flags.get_access(), AccessFlags::Read);
    assert_eq!(flags.get_create(), CreateFlags::empty());
    assert_eq!(flags.get_state(), StateFlags::empty());
    unsafe {
        assert_eq!(
            path_input([255u8].as_ptr().cast(), 1),
            Err(Status::InvalidArgument)
        );
    }
}
#[test]
fn filesystem_validation() {
    unsafe {
        let mut stats = Statistics {
            size: 72,
            kind: 99,
            ..Statistics::default()
        };
        assert_eq!(
            xila_file_get_statistics(ptr::null_mut(), &mut stats),
            Status::InvalidArgument
        );
        assert_eq!(stats.kind, 99);
        assert_eq!(
            xila_file_set_size(ptr::null_mut(), 0),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_directory_get_statistics(ptr::null(), c"".as_ptr(), 0, 0, &mut stats),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_directory_create(ptr::null(), c"a".as_ptr(), 1),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_directory_remove(ptr::null(), c"a".as_ptr(), 1, 0),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_directory_rename(ptr::null(), c"a".as_ptr(), 1, ptr::null(), c"b".as_ptr(), 1),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_directory_iterator_open(ptr::null(), c"".as_ptr(), 0, ptr::null_mut()),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_directory_iterator_next(
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut()
            ),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_directory_iterator_rewind(ptr::null_mut()),
            Status::InvalidArgument
        );
        assert_eq!(xila_directory_iterator_close(ptr::null_mut()), Status::Ok);
        use crate::metadata::{STATISTICS_FIRST_SIZE, validate_output};
        assert_eq!(validate_output(&mut stats, STATISTICS_FIRST_SIZE), Ok(()));
        stats.size = 71;
        assert_eq!(
            validate_output(&mut stats, STATISTICS_FIRST_SIZE),
            Err(Status::InvalidArgument)
        );
    }
    assert_eq!(core::mem::size_of::<Statistics>(), 72);
    assert_eq!(core::mem::offset_of!(Statistics, file_size), 24);
    assert_eq!(core::mem::offset_of!(Statistics, access_nanoseconds), 48);
    std::println!(
        "File={} Directory={} DirectoryIterator={} Statistics={}",
        core::mem::size_of::<File>(),
        core::mem::size_of::<Directory>(),
        core::mem::size_of::<DirectoryIterator>(),
        core::mem::size_of::<Statistics>()
    );
}
#[test]
fn a_versioned_output_can_be_shorter_or_longer_than_the_structure() {
    // A later structure: the last word is a field that a first version does not have.
    #[repr(C)]
    struct Later {
        size: u32,
        first: u32,
        appended: u32,
    }
    let value = Later {
        size: 12,
        first: 7,
        appended: 9,
    };
    for (declared, expected) in [(8, [12, 7, 0, 0]), (12, [12, 7, 9, 0]), (16, [12, 7, 9, 0])] {
        let mut output = [declared, 0, 0, 0_u32];
        let pointer = output.as_mut_ptr().cast::<Later>();
        // SAFETY: the array is aligned and larger than each declared size.
        unsafe {
            assert_eq!(crate::metadata::validate_output(pointer, 8), Ok(()));
            crate::metadata::write_output(pointer, &value);
        }
        assert_eq!(output, expected);
    }
}
#[test]
fn kind_values_are_explicit() {
    use file_system::Kind;
    for (kind, value) in [
        (Kind::File, XILA_KIND_FILE),
        (Kind::Directory, XILA_KIND_DIRECTORY),
        (Kind::BlockDevice, XILA_KIND_BLOCK_DEVICE),
        (Kind::CharacterDevice, XILA_KIND_CHARACTER_DEVICE),
        (Kind::Pipe, XILA_KIND_PIPE),
        (Kind::Socket, XILA_KIND_SOCKET),
        (Kind::SymbolicLink, XILA_KIND_SYMLINK),
    ] {
        assert_eq!(kind_value(kind), value);
    }
}
#[test]
fn resolver_errors_report_the_status_of_their_kind() {
    use io_error::ResolveError;
    assert_eq!(
        Status::from(ResolveError::NoAnswer),
        Status::NameNotResolved
    );
    assert_eq!(Status::from(ResolveError::Failure), Status::ResolverFailure);
    assert_eq!(
        Status::from(ResolveError::InvalidName),
        Status::InvalidDnsName
    );
    assert_eq!(Status::from(ResolveError::NoInterface), Status::Unavailable);
    for &error in ResolveError::ALL {
        assert_eq!(Status::from(error) as u32, u32::from(error.id()));
        assert_eq!(Status::from(error), Status::from(error.kind()));
    }
}

#[test]
fn status_and_kind_match_frozen_wire_table() {
    use io_error::Kind;
    let rows = [
        (Kind::InvalidArgument, Status::InvalidArgument, 0x0101),
        (Kind::InvalidData, Status::InvalidData, 0x0102),
        (Kind::PermissionDenied, Status::PermissionDenied, 0x0103),
        (
            Kind::OperationNotPermitted,
            Status::OperationNotPermitted,
            0x0104,
        ),
        (Kind::InputOutput, Status::InputOutput, 0x0105),
        (Kind::OutOfMemory, Status::OutOfMemory, 0x0106),
        (Kind::WouldBlock, Status::WouldBlock, 0x0107),
        (Kind::ResourceBusy, Status::ResourceBusy, 0x0108),
        (Kind::Interrupted, Status::Interrupted, 0x0109),
        (Kind::TimedOut, Status::TimedOut, 0x010A),
        (Kind::Unsupported, Status::Unsupported, 0x010B),
        (Kind::Overflow, Status::Overflow, 0x010C),
        (Kind::WriteZero, Status::WriteZero, 0x010D),
        (Kind::NoBuffers, Status::NoBuffers, 0x010E),
        (Kind::NotFound, Status::NotFound, 0x010F),
        (Kind::AlreadyExists, Status::AlreadyExists, 0x0110),
        (Kind::InvalidFlags, Status::InvalidFlags, 0x0111),
        (Kind::InvalidState, Status::InvalidState, 0x0112),
        (Kind::NotImplemented, Status::NotImplemented, 0x0113),
        (Kind::ExecFormat, Status::ExecFormat, 0x0114),
        (Kind::NoChild, Status::NoChild, 0x0115),
        (
            Kind::ArgumentListTooLong,
            Status::ArgumentListTooLong,
            0x0116,
        ),
        (Kind::Deadlock, Status::Deadlock, 0x0117),
        (Kind::BadDescriptor, Status::BadDescriptor, 0x0201),
        (Kind::InvalidPath, Status::InvalidPath, 0x0202),
        (
            Kind::MissingPathComponent,
            Status::MissingPathComponent,
            0x0203,
        ),
        (Kind::MissingFinalEntry, Status::MissingFinalEntry, 0x0204),
        (Kind::NameTooLong, Status::NameTooLong, 0x0205),
        (Kind::SymlinkLoop, Status::SymlinkLoop, 0x0206),
        (Kind::NotADirectory, Status::NotADirectory, 0x0207),
        (Kind::IsADirectory, Status::IsADirectory, 0x0208),
        (Kind::DirectoryNotEmpty, Status::DirectoryNotEmpty, 0x0209),
        (Kind::NoSpace, Status::NoSpace, 0x020A),
        (Kind::FileTooLarge, Status::FileTooLarge, 0x020B),
        (Kind::ProcessFileLimit, Status::ProcessFileLimit, 0x020C),
        (Kind::SystemFileLimit, Status::SystemFileLimit, 0x020D),
        (Kind::CrossDevice, Status::CrossDevice, 0x020E),
        (Kind::PathEscapesRoot, Status::PathEscapesRoot, 0x020F),
        (Kind::CorruptData, Status::CorruptData, 0x0210),
        (Kind::MissingAttribute, Status::MissingAttribute, 0x0211),
        (Kind::StaleHandle, Status::StaleHandle, 0x0212),
        (Kind::ReadOnlyFileSystem, Status::ReadOnlyFileSystem, 0x0213),
        (Kind::InvalidSeek, Status::InvalidSeek, 0x0214),
        (Kind::DeviceUnavailable, Status::Unavailable, 0x0301),
        (Kind::NoSuchTask, Status::NoSuchTask, 0x0302),
        (
            Kind::InappropriateIoControl,
            Status::InappropriateIoControl,
            0x0303,
        ),
        (Kind::ConnectionRefused, Status::ConnectionRefused, 0x0401),
        (Kind::ConnectionReset, Status::ConnectionReset, 0x0402),
        (Kind::ConnectionAborted, Status::ConnectionAborted, 0x0403),
        (Kind::NotConnected, Status::NotConnected, 0x0404),
        (Kind::AlreadyConnected, Status::AlreadyConnected, 0x0405),
        (Kind::AddressInUse, Status::AddressInUse, 0x0406),
        (
            Kind::AddressNotAvailable,
            Status::AddressNotAvailable,
            0x0407,
        ),
        (
            Kind::DestinationRequired,
            Status::DestinationRequired,
            0x0408,
        ),
        (Kind::HostUnreachable, Status::HostUnreachable, 0x0409),
        (Kind::NetworkUnreachable, Status::NetworkUnreachable, 0x040A),
        (Kind::NetworkDown, Status::NetworkDown, 0x040B),
        (Kind::BrokenPipe, Status::BrokenPipe, 0x040C),
        (Kind::MessageTooLarge, Status::MessageTooLarge, 0x040D),
        (Kind::DatagramTruncated, Status::DatagramTruncated, 0x040E),
        (
            Kind::SocketOperationUnsupported,
            Status::SocketOperationUnsupported,
            0x040F,
        ),
        (
            Kind::ProtocolUnsupported,
            Status::ProtocolUnsupported,
            0x0410,
        ),
        (
            Kind::AddressFamilyUnsupported,
            Status::AddressFamilyUnsupported,
            0x0411,
        ),
        (Kind::InProgress, Status::InProgress, 0x0412),
        (Kind::AlreadyInProgress, Status::AlreadyInProgress, 0x0413),
        (Kind::ProtocolError, Status::ProtocolError, 0x0414),
        (Kind::NotASocket, Status::NotASocket, 0x0415),
        (Kind::InvalidDnsName, Status::InvalidDnsName, 0x0501),
        (
            Kind::UnsupportedDnsQuery,
            Status::UnsupportedDnsQuery,
            0x0502,
        ),
        (Kind::NameNotResolved, Status::NameNotResolved, 0x0503),
        (
            Kind::ResolverTemporaryFailure,
            Status::ResolverTemporaryFailure,
            0x0504,
        ),
        (Kind::ResolverFailure, Status::ResolverFailure, 0x0505),
    ];
    assert_eq!(rows.len(), Kind::ALL.len());
    for (kind, status, id) in rows {
        assert_eq!(Status::from(kind), status);
        assert_eq!(status.io_kind(), Some(kind));
        assert_eq!(status as u32, id);
    }
    for (status, id) in [
        (Status::Ok, 0),
        (Status::End, 0x0701),
        (Status::BufferTooSmall, 0x0702),
        (Status::InvalidMemory, 0x0703),
    ] {
        assert_eq!(status.io_kind(), None);
        assert_eq!(status as u32, id);
    }
}
#[test]
fn nulls_and_uninitialized_time() {
    unsafe {
        assert_eq!(
            xila_file_open(ptr::null(), ptr::null(), 0, 1, ptr::null_mut()),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_directory_open(ptr::null(), ptr::null(), 0, 1, ptr::null_mut()),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_file_read(ptr::null_mut(), ptr::null_mut(), 0, ptr::null_mut()),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_file_write(ptr::null_mut(), ptr::null(), 0, ptr::null_mut()),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_file_seek(ptr::null_mut(), 0, 0, ptr::null_mut()),
            Status::InvalidArgument
        );
        assert_eq!(xila_file_flush(ptr::null_mut()), Status::InvalidArgument);
        assert_eq!(xila_file_close(ptr::null_mut()), Status::Ok);
        xila_directory_close(ptr::null_mut());
        let mut mono = 123;
        let mut real = 456;
        assert_eq!(xila_time_monotonic(&mut mono), Status::Unavailable);
        assert_eq!(xila_time_realtime(&mut real), Status::Unavailable);
        assert_eq!((mono, real), (123, 456));
        assert_eq!(
            xila_time_monotonic(ptr::null_mut()),
            Status::InvalidArgument
        );
        assert_eq!(xila_time_realtime(ptr::null_mut()), Status::InvalidArgument);
        // No clock is installed: resolution is unavailable, bad arguments still
        // fail first, and the output is untouched.
        let mut resolution = 789;
        for clock in [XILA_CLOCK_MONOTONIC, XILA_CLOCK_REALTIME] {
            assert_eq!(
                xila_time_resolution(clock, &mut resolution),
                Status::Unavailable
            );
            assert_eq!(
                xila_time_resolution(clock, ptr::null_mut()),
                Status::InvalidArgument
            );
        }
        assert_eq!(
            xila_time_resolution(2, &mut resolution),
            Status::InvalidArgument
        );
        assert_eq!(resolution, 789);
        // Sleeping needs the executor's timer, not the manager.
        assert_eq!(xila_time_sleep(0), Status::Ok);
        let clock = &::time::EmbassyClock;
        let start = ::time::MonotonicClock::now(clock);
        assert_eq!(xila_time_sleep(2_000_000), Status::Ok);
        let elapsed = ::time::MonotonicClock::now(clock) - start;
        assert!(elapsed >= core::time::Duration::from_millis(2));
        // No entropy source is installed: only an empty fill can succeed.
        let mut bytes = [0x5A_u8; 4];
        assert_eq!(xila_random_fill(ptr::null_mut(), 0), Status::Ok);
        assert_eq!(xila_random_fill(bytes.as_mut_ptr().cast(), 0), Status::Ok);
        assert_eq!(
            xila_random_fill(ptr::null_mut(), 1),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_random_fill(bytes.as_mut_ptr().cast(), isize::MAX as usize + 1),
            Status::InvalidArgument
        );
        assert_eq!(
            xila_random_fill(bytes.as_mut_ptr().cast(), bytes.len()),
            Status::Unavailable
        );
        assert_eq!(bytes, [0x5A; 4]);
    }
    std::println!(
        "File={} Directory={}",
        core::mem::size_of::<File>(),
        core::mem::size_of::<Directory>()
    );
}

/// A host that never starts a child: process identity and environment need no more.
struct NoSpawnHost(&'static task::Manager);
impl ProcessHost for NoSpawnHost {
    fn task_manager(&self) -> &'static task::Manager {
        self.0
    }
    fn virtual_file_system(&self) -> &'static virtual_file_system::VirtualFileSystem {
        unreachable!("no root directory is granted")
    }
    fn spawn(&'static self, _: SpawnRequest) -> SpawnFuture {
        Box::pin(async { Err(Status::Unsupported) })
    }
}

std::thread_local! {
    static EXPECTED: core::cell::Cell<(u32, u32)> = const { core::cell::Cell::new((0, 0)) };
}

macro_rules! check {
    ($condition:expr) => {
        if !$condition {
            return line!() as i32;
        }
    };
}

/// Runs on a plain task, not a coroutine: calls that cannot suspend must say so.
unsafe extern "C" fn probe_entry(startup: *const XilaStartup) -> i32 {
    let startup = unsafe { &*startup };
    let system_table = unsafe { &*startup.system_table };
    let process = startup.process;
    check!(!process.is_null() && startup.root.is_null());
    let (mut id, mut parent) = (u32::MAX, u32::MAX);
    let mut length = 99;
    let mut buffer = [b'#'; 8];
    unsafe {
        check!((system_table.process_id)(process, &mut id) == Status::Ok);
        check!((system_table.process_parent_id)(process, &mut parent) == Status::Ok);
        check!((id, parent) == EXPECTED.get());
        // Only a process running on its own coroutine can exit.
        check!((system_table.process_exit)(process, 3) == Status::Unsupported);
        check!((system_table.process_exit)(ptr::null(), 3) == Status::InvalidArgument);
        // A missing variable leaves the length untouched.
        check!(
            (system_table.env_get)(
                process,
                c"K".as_ptr(),
                1,
                buffer.as_mut_ptr().cast(),
                8,
                &mut length
            ) == Status::NotFound
        );
        check!(length == 99);
        check!(
            (system_table.env_set)(process, c"K".as_ptr(), 1, c"value".as_ptr(), 5) == Status::Ok
        );
        check!(
            (system_table.env_get)(
                process,
                c"K".as_ptr(),
                1,
                buffer.as_mut_ptr().cast(),
                8,
                &mut length
            ) == Status::Ok
        );
        check!(length == 5 && &buffer == b"value###");
        check!(
            (system_table.env_get)(
                process,
                c"K".as_ptr(),
                1,
                buffer.as_mut_ptr().cast(),
                4,
                &mut length
            ) == Status::BufferTooSmall
        );
        check!(length == 5 && &buffer == b"value###");
        // Enumeration uses byte counts and does not modify a short buffer.
        check!(
            (system_table.env_entry)(process, 0, ptr::null_mut(), 0, &mut length)
                == Status::BufferTooSmall
        );
        check!(length == 7);
        check!(
            (system_table.env_entry)(process, 0, buffer.as_mut_ptr().cast(), 6, &mut length)
                == Status::BufferTooSmall
        );
        check!(length == 7 && &buffer == b"value###");
        check!(
            (system_table.env_entry)(process, 0, buffer.as_mut_ptr().cast(), 7, &mut length)
                == Status::Ok
        );
        check!(length == 7 && &buffer == b"K=value#");

        check!((system_table.env_set)(process, c"AB".as_ptr(), 2, c"".as_ptr(), 0) == Status::Ok);
        check!(
            (system_table.env_entry)(process, 1, buffer.as_mut_ptr().cast(), 8, &mut length)
                == Status::Ok
        );
        check!(length == 3 && &buffer[..3] == b"AB=");
        check!(
            (system_table.env_entry)(process, 2, ptr::null_mut(), 0, &mut length)
                == Status::NotFound
        );
        check!(length == 3 && &buffer[..3] == b"AB=");
        check!(
            (system_table.env_entry)(process, 0, ptr::null_mut(), 1, &mut length)
                == Status::InvalidArgument
        );
        check!(
            (system_table.env_entry)(process, 0, ptr::null_mut(), 0, ptr::null_mut())
                == Status::InvalidArgument
        );
        check!(
            (system_table.env_entry)(ptr::null(), 0, ptr::null_mut(), 0, &mut length)
                == Status::InvalidArgument
        );
        check!((system_table.env_remove)(process, c"AB".as_ptr(), 2) == Status::Ok);
        // Invalid names and values.
        for name in [&b""[..], b"A=B", b"A\0B", b"\xff"] {
            check!(
                (system_table.env_set)(process, name.as_ptr().cast(), name.len(), c"v".as_ptr(), 1)
                    == Status::InvalidArgument
            );
            check!(
                (system_table.env_get)(
                    process,
                    name.as_ptr().cast(),
                    name.len(),
                    ptr::null_mut(),
                    0,
                    &mut length
                ) == Status::InvalidArgument
            );
            check!(
                (system_table.env_remove)(process, name.as_ptr().cast(), name.len())
                    == Status::InvalidArgument
            );
        }
        check!(
            (system_table.env_set)(process, c"K".as_ptr(), 1, c"a".as_ptr(), usize::MAX)
                == Status::InvalidArgument
        );
        check!(
            (system_table.env_set)(process, c"K".as_ptr(), 1, ptr::null(), 1)
                == Status::InvalidArgument
        );
        check!((system_table.env_set)(process, c"K".as_ptr(), 1, ptr::null(), 0) == Status::Ok);
        check!(
            (system_table.env_get)(process, c"K".as_ptr(), 1, ptr::null_mut(), 0, &mut length)
                == Status::Ok
        );
        check!(length == 0);
        check!((system_table.env_remove)(process, c"K".as_ptr(), 1) == Status::Ok);
        check!((system_table.env_remove)(process, c"K".as_ptr(), 1) == Status::Ok);
        check!(
            (system_table.env_entry)(process, 0, ptr::null_mut(), 0, &mut length)
                == Status::NotFound
        );
        // Wait needs a child this process spawned.
        check!(
            (system_table.process_wait)(process, ptr::null_mut(), 0, ptr::null_mut())
                == Status::InvalidArgument
        );
        check!((system_table.process_child_close)(ptr::null_mut()) == Status::Ok);
    }
    0
}

unsafe extern "C" fn quiet_entry(startup: *const XilaStartup) -> i32 {
    let startup = unsafe { &*startup };
    let system_table = unsafe { &*startup.system_table };
    let process = startup.process;
    if !process.is_null() {
        let mut id = 0;
        let mut length = 0;
        unsafe {
            check!((system_table.process_id)(process, &mut id) == Status::Ok);
            check!((system_table.process_parent_id)(process, &mut id) == Status::Ok);
            check!(
                (system_table.env_get)(
                    process,
                    c"NAME".as_ptr(),
                    4,
                    ptr::null_mut(),
                    0,
                    &mut length
                ) == Status::NotFound
            );
            check!((system_table.env_remove)(process, c"NAME".as_ptr(), 4) == Status::Ok);
        }
    }
    0
}

#[task::test]
async fn process_identity_and_environment_without_a_coroutine() {
    let tasks = task::test_manager();
    let task = tasks.get_current_task_identifier().await;
    let host: &'static NoSpawnHost = Box::leak(Box::new(NoSpawnHost(tasks)));
    EXPECTED.set((
        identifier(task),
        identifier(tasks.get_parent(task).unwrap()),
    ));
    let mut heap = Heap::new();
    let mut state = HostState::new(Vec::new(), None, None, None);
    let status = unsafe {
        enter(
            NonNull::from(&mut state),
            probe_entry,
            NonNull::from(&mut heap),
            Some((host, task)),
        )
    };
    assert_eq!(status, 0, "line of the failed check");
    // A task that left no variables behind.
    assert!(tasks.get_environment_variables(task).unwrap().is_empty());
}

/// An empty environment and the process capability itself take no allocation:
/// the capability lives in the caller's host state, and the environment is the
/// task's own, empty until something sets a variable.
#[task::test]
async fn process_capability_and_empty_environment_allocate_nothing() {
    let tasks = task::test_manager();
    let task = tasks.get_current_task_identifier().await;
    let host: &'static NoSpawnHost = Box::leak(Box::new(NoSpawnHost(tasks)));
    let mut heap = Heap::new();
    let mut state = HostState::new(Vec::new(), None, None, None);
    let before = testing_support::MemoryManager::thread_allocations();
    let status_with = unsafe {
        enter(
            NonNull::from(&mut state),
            quiet_entry,
            NonNull::from(&mut heap),
            Some((host, task)),
        )
    };
    let with = testing_support::MemoryManager::thread_allocations().since(before);
    let before = testing_support::MemoryManager::thread_allocations();
    let status_without = unsafe {
        enter(
            NonNull::from(&mut state),
            quiet_entry,
            NonNull::from(&mut heap),
            None,
        )
    };
    let without = testing_support::MemoryManager::thread_allocations().since(before);
    assert_eq!((status_with, status_without), (0, 0));
    assert_eq!(with.allocations(), 0);
    assert_eq!(without.allocations(), 0);
}

unsafe extern "C" fn return_entry(startup: *const XilaStartup) -> i32 {
    let startup = unsafe { &*startup };
    let system_table = unsafe { &*startup.system_table };
    check!(startup.argument_count == 1);
    unsafe {
        check!(
            (system_table.env_set)(startup.process, c"NAME".as_ptr(), 4, c"v".as_ptr(), 1)
                == Status::Ok
        )
    };
    4
}

unsafe extern "C" fn exit_entry(startup: *const XilaStartup) -> i32 {
    let startup = unsafe { &*startup };
    let system_table = unsafe { &*startup.system_table };
    check!(startup.argument_count == 1);
    unsafe {
        check!(
            (system_table.env_set)(startup.process, c"NAME".as_ptr(), 4, c"v".as_ptr(), 1)
                == Status::Ok
        );
        let _ = (system_table.process_exit)(startup.process, 5);
    }
    1 // Exit returned.
}

/// Leaving through `xila_process_exit` frees exactly what returning does: the
/// startup strings, the explicit environment and the coroutine stack.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[cfg_attr(miri, ignore = "Miri cannot switch stacks")]
#[task::test]
async fn exit_and_return_release_the_same_memory() {
    let tasks = task::test_manager();
    let task = tasks.get_current_task_identifier().await;
    let host: &'static NoSpawnHost = Box::leak(Box::new(NoSpawnHost(tasks)));
    let run = async |entry: unsafe extern "C" fn(*const XilaStartup) -> i32| {
        let before = testing_support::MemoryManager::thread_allocations();
        let heap = Box::into_raw(Box::new(Heap::new()));
        let state = Box::into_raw(Box::new(HostState::new(
            vec!["argument".into()],
            None,
            None,
            None,
        )));
        let launch = ProcessLaunch {
            host,
            environment: Some(vec![
                task::EnvironmentVariable::new("A", "1"),
                task::EnvironmentVariable::new("B", "2"),
            ]),
            root: None,
            network: 0,
        };
        // SAFETY: the bounded entries fit the stack and never unwind, and the closure
        // moves everything it owns into `run`.
        let (handle, _) = unsafe {
            stackful::spawn_with_result(
                tasks,
                task,
                "process",
                stackful::Stack::new(32 * 1024),
                move || {
                    launch.run(
                        NonNull::new_unchecked(state),
                        entry,
                        NonNull::new_unchecked(heap),
                    )
                },
                |status| status as isize,
            )
            .await
            .unwrap()
        };
        let status = handle.join().await;
        task::yield_now().await;
        drop(unsafe { Box::from_raw(state) });
        drop(unsafe { Box::from_raw(heap) });
        let delta = testing_support::MemoryManager::thread_allocations().since(before);
        (status, delta.net_bytes())
    };
    // The first runs grow the task manager's retained pool.
    run(return_entry).await;
    run(exit_entry).await;
    let (returned, returned_bytes) = run(return_entry).await;
    let (exited, exited_bytes) = run(exit_entry).await;
    assert_eq!((returned, exited), (4, 5));
    assert_eq!(returned_bytes, 0);
    assert_eq!(exited_bytes, returned_bytes);
}

/// Address of a local variable of [`stack_position_entry`].
static ENTRY_STACK_POSITION: portable_atomic::AtomicUsize = portable_atomic::AtomicUsize::new(0);

unsafe extern "C" fn stack_position_entry(_: *const XilaStartup) -> i32 {
    let position = 0_u8;
    ENTRY_STACK_POSITION.store(
        core::hint::black_box(&raw const position) as usize,
        portable_atomic::Ordering::Relaxed,
    );
    0
}

/// The setup of a process must leave nothing large on the stack of the program: that
/// memory stays in use for the whole life of the program. See #1570.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[cfg_attr(miri, ignore = "Miri cannot switch stacks")]
#[task::test]
async fn process_setup_leaves_the_stack_to_the_program() {
    const MAXIMUM: i32 = 1024;

    let tasks = task::test_manager();
    let task = tasks.get_current_task_identifier().await;
    let host: &'static NoSpawnHost = Box::leak(Box::new(NoSpawnHost(tasks)));
    let heap = Box::into_raw(Box::new(Heap::new()));
    let state = Box::into_raw(Box::new(HostState::new(Vec::new(), None, None, None)));
    let launch = ProcessLaunch {
        host,
        environment: None,
        root: None,
        network: 0,
    };
    // SAFETY: the entry fits the stack and never unwinds, and the closure moves
    // everything it owns into `run`.
    let (handle, _) = unsafe {
        stackful::spawn_with_result(
            tasks,
            task,
            "process",
            stackful::Stack::new(32 * 1024),
            move || {
                let position = 0_u8;
                let start = core::hint::black_box(&raw const position) as usize;
                let status = launch.run(
                    NonNull::new_unchecked(state),
                    stack_position_entry,
                    NonNull::new_unchecked(heap),
                );
                if status != 0 {
                    return -1;
                }
                let entry = ENTRY_STACK_POSITION.load(portable_atomic::Ordering::Relaxed);
                (start - entry) as i32
            },
            |used| used,
        )
        .await
        .unwrap()
    };
    let used = handle.join().await;
    drop(unsafe { Box::from_raw(state) });
    drop(unsafe { Box::from_raw(heap) });
    assert!(used >= 0, "the launch failed");
    assert!(
        used < MAXIMUM,
        "the launch keeps {used} bytes below the program, at most {MAXIMUM} are allowed"
    );
}

/// A process cancelled while it holds graphics objects must not leave the identity file
/// pickers act with (the task of its last call) behind: a task identifier is reused, and
/// whoever inherits it would act as the dead process.
#[cfg(feature = "graphics")]
#[task::test]
async fn release_drops_the_graphics_state_with_its_task_identity() {
    let tasks = task::test_manager();
    let task = tasks.get_current_task_identifier().await;
    let users = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        ::time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let vfs = Box::leak(Box::new(virtual_file_system::VirtualFileSystem::new(
        tasks,
        users,
        time,
        memory_file_system::FileSystem::new(),
        1,
    )));
    let mut state = HostState::new(Vec::new(), None, None, None);
    state.resources.graphics = Some(Box::new(::graphics::call::State::with_file_system(
        None, vfs, task,
    )));
    assert_eq!(
        state
            .resources
            .graphics
            .as_ref()
            .and_then(|graphics| graphics.file_system_task()),
        Some(task)
    );
    // SAFETY: nothing runs the program, and the state is where it ran.
    unsafe { HostState::release(NonNull::from(&mut state)) };
    assert!(state.resources.graphics.is_none(), "the identity is gone");
    // Releasing again does nothing.
    unsafe { HostState::release(NonNull::from(&mut state)) };
}

std::thread_local! {
    /// Start and length of the host state under test.
    static HOST_STATE: core::cell::Cell<(usize, usize)> = const { core::cell::Cell::new((0, 0)) };
}

/// Whether `address` lies in the host state, not on the calling coroutine's stack.
fn in_host_state(address: usize) -> bool {
    let (start, length) = HOST_STATE.get();
    (start..start + length).contains(&address)
}

unsafe fn startup_in_host_state(startup: *const XilaStartup) -> i32 {
    check!(in_host_state(startup as usize));
    let startup = unsafe { &*startup };
    check!(in_host_state(startup.process as usize));
    // The resources `xila_process_exit` empties are in the state, behind the capability.
    let resources = unsafe { (*startup.process).resources };
    check!(in_host_state(resources as usize));
    check!(in_host_state(ptr::from_ref(&startup.program_name) as usize));
    let name = unsafe { &(*resources).program_name };
    check!(in_host_state(ptr::from_ref(name) as usize));
    check!(name == "process");
    check!(startup.program_name.data == name.as_ptr().cast());
    check!(startup.program_name.length == name.len());
    0
}

unsafe extern "C" fn located_return_entry(startup: *const XilaStartup) -> i32 {
    let failed = unsafe { startup_in_host_state(startup) };
    if failed != 0 { failed } else { 4 }
}

unsafe extern "C" fn located_exit_entry(startup: *const XilaStartup) -> i32 {
    let failed = unsafe { startup_in_host_state(startup) };
    if failed != 0 {
        return failed;
    }
    let startup = unsafe { &*startup };
    let system_table = unsafe { &*startup.system_table };
    let _ = unsafe { (system_table.process_exit)(startup.process, 5) };
    1 // Exit returned.
}

/// The startup block, the process capability and the resources it empties on exit
/// belong to the host state the loader owns, whichever way the entry ends, so nothing
/// the exit path or the SDK reads is stored in the coroutine's frames (#766). The
/// standard streams, which need a file system to open, are checked in the C tests
/// crate.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[cfg_attr(miri, ignore = "Miri cannot switch stacks")]
#[task::test]
async fn startup_block_and_capability_stay_off_the_coroutine_stack() {
    let tasks = task::test_manager();
    let task = tasks.get_current_task_identifier().await;
    let host: &'static NoSpawnHost = Box::leak(Box::new(NoSpawnHost(tasks)));
    for (entry, expected) in [
        (
            located_return_entry as unsafe extern "C" fn(*const XilaStartup) -> i32,
            4,
        ),
        (located_exit_entry, 5),
    ] {
        let heap = Box::into_raw(Box::new(Heap::new()));
        let state = Box::into_raw(Box::new(HostState::new(Vec::new(), None, None, None)));
        HOST_STATE.set((state as usize, core::mem::size_of::<HostState>()));
        let launch = ProcessLaunch {
            host,
            environment: None,
            root: None,
            network: 0,
        };
        // SAFETY: the bounded entries fit the stack and never unwind, and the closure
        // holds only pointers to the state and heap, which outlive the run.
        let (handle, _) = unsafe {
            stackful::spawn_with_result(
                tasks,
                task,
                "process",
                stackful::Stack::new(32 * 1024),
                move || {
                    launch.run(
                        NonNull::new_unchecked(state),
                        entry,
                        NonNull::new_unchecked(heap),
                    )
                },
                |status| status as isize,
            )
            .await
            .unwrap()
        };
        assert_eq!(handle.join().await, expected, "line of the failed check");
        task::yield_now().await;
        drop(unsafe { Box::from_raw(state) });
        drop(unsafe { Box::from_raw(heap) });
    }
}

#[cfg(all(
    feature = "graphics",
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[task::test]
async fn graphics_window_wait_event_suspends_native_coroutine_until_event_or_timeout() {
    use core::task::{Context, Poll};
    use core::time::Duration;
    use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
    use file_system::{
        ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
        MountOperations, Size,
    };
    use portable_atomic::{AtomicBool, Ordering};
    use shared::AnyByLayout;

    struct Screen;
    impl MountOperations for Screen {}
    impl DirectCharacterDevice for Screen {}
    impl DirectBaseOperations for Screen {
        fn read(
            &self,
            _: &mut Context<'_>,
            _: &mut [u8],
            _: Size,
        ) -> Poll<io_error::Result<usize>> {
            Poll::Ready(Err(io_error::Kind::Unsupported))
        }
        fn write(
            &self,
            _: &mut Context<'_>,
            bytes: &[u8],
            _: Size,
        ) -> Poll<io_error::Result<usize>> {
            Poll::Ready(Ok(bytes.len()))
        }
        fn control(
            &self,
            _: &mut Context<'_>,
            command: ControlCommandIdentifier,
            _: &AnyByLayout,
            output: &mut AnyByLayout,
        ) -> Poll<io_error::Result<()>> {
            Poll::Ready(match command {
                GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                    .map(|resolution| *resolution = Point::new(320, 240)),
                WAS_RESIZED::IDENTIFIER => {
                    WAS_RESIZED::cast_output(output).map(|resized| *resized = 0)
                }
                SET_DRAWING_AREA::IDENTIFIER => Ok(()),
                _ => Err(io_error::Kind::Unsupported),
            })
        }
    }

    struct GraphicsHost {
        tasks: &'static task::Manager,
        vfs: &'static virtual_file_system::VirtualFileSystem,
        graphics: &'static ::graphics::Manager,
    }
    impl ProcessHost for GraphicsHost {
        fn task_manager(&self) -> &'static task::Manager {
            self.tasks
        }
        fn virtual_file_system(&self) -> &'static virtual_file_system::VirtualFileSystem {
            self.vfs
        }
        fn graphics_manager(&self) -> Option<&'static ::graphics::Manager> {
            Some(self.graphics)
        }
        fn spawn(&'static self, _: SpawnRequest) -> SpawnFuture {
            Box::pin(async { Err(Status::Unsupported) })
        }
    }

    static ENTERED_INDEFINITE_WAIT: AtomicBool = AtomicBool::new(false);
    ENTERED_INDEFINITE_WAIT.store(false, Ordering::Release);

    unsafe extern "C" fn wait_event_entry(startup: *const XilaStartup) -> i32 {
        use ::graphics::call::{Function, WAIT_WITHOUT_TIME_LIMIT};

        let startup = unsafe { &*startup };
        let system_table = unsafe { &*startup.system_table };
        let process = startup.process;
        let mut window: usize = 0;
        let status = unsafe {
            (system_table.graphics_call)(
                process,
                Function::WindowCreate.id(),
                ptr::null(),
                0,
                (&raw mut window).cast(),
            )
        };
        check!(status == Status::Ok && window != 0);

        let mut event = [0u8; 40];
        let mut required = 0u32;
        loop {
            let arguments = [
                window,
                1,
                event.as_mut_ptr() as usize,
                event.len(),
                (&raw mut required) as usize,
            ];
            let status = unsafe {
                (system_table.graphics_call)(
                    process,
                    Function::WindowPopEvent.id(),
                    arguments.as_ptr(),
                    arguments.len() as u32,
                    ptr::null_mut(),
                )
            };
            if status == Status::End {
                break;
            }
            check!(status == Status::Ok);
        }

        // Bounded timeout returns End after suspending on the executor timer.
        let timed_arguments = [window, 10];
        let status = unsafe {
            (system_table.graphics_call)(
                process,
                Function::WindowWaitEvent.id(),
                timed_arguments.as_ptr(),
                timed_arguments.len() as u32,
                ptr::null_mut(),
            )
        };
        check!(status == Status::End);

        // Indefinite wait suspends until an LVGL event wakes the window.
        ENTERED_INDEFINITE_WAIT.store(true, Ordering::Release);
        let indefinite_arguments = [window, WAIT_WITHOUT_TIME_LIMIT as usize];
        let status = unsafe {
            (system_table.graphics_call)(
                process,
                Function::WindowWaitEvent.id(),
                indefinite_arguments.as_ptr(),
                indefinite_arguments.len() as u32,
                ptr::null_mut(),
            )
        };
        check!(status == Status::Ok);

        let pop_arguments = [
            window,
            1,
            event.as_mut_ptr() as usize,
            event.len(),
            (&raw mut required) as usize,
        ];
        let status = unsafe {
            (system_table.graphics_call)(
                process,
                Function::WindowPopEvent.id(),
                pop_arguments.as_ptr(),
                pop_arguments.len() as u32,
                ptr::null_mut(),
            )
        };
        check!(status == Status::Ok);

        let delete_arguments = [window];
        let status = unsafe {
            (system_table.graphics_call)(
                process,
                Function::ObjectDelete.id(),
                delete_arguments.as_ptr(),
                delete_arguments.len() as u32,
                ptr::null_mut(),
            )
        };
        check!(status == Status::Ok);
        0
    }

    let tasks = task::test_manager();
    let task = tasks.get_current_task_identifier().await;
    let spawner = tasks.get_spawner(task).unwrap();
    let users = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        ::time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let vfs = Box::leak(Box::new(virtual_file_system::VirtualFileSystem::new(
        tasks,
        users,
        time,
        memory_file_system::FileSystem::new(),
        1,
    )));
    let manager: &'static ::graphics::Manager = Box::leak(Box::new(
        ::graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false).await,
    ));
    let host: &'static GraphicsHost = Box::leak(Box::new(GraphicsHost {
        tasks,
        vfs,
        graphics: manager,
    }));

    let heap = Box::into_raw(Box::new(Heap::new()));
    let state = Box::into_raw(Box::new(HostState::new(Vec::new(), None, None, None)));
    let launch = ProcessLaunch {
        host,
        environment: None,
        root: None,
        network: 0,
    };
    let (handle, _) = unsafe {
        stackful::spawn_with_result(
            tasks,
            task,
            "graphics wait",
            stackful::Stack::new(64 * 1024),
            move || {
                launch.run(
                    NonNull::new_unchecked(state),
                    wait_event_entry,
                    NonNull::new_unchecked(heap),
                )
            },
            |status| status as isize,
        )
        .await
        .unwrap()
    };

    let (sender, _) = tasks
        .spawn(task, "send close", Some(spawner), move |_| async move {
            while !ENTERED_INDEFINITE_WAIT.load(Ordering::Acquire) {
                task::yield_now().await;
            }
            task::sleep(Duration::from_millis(10)).await;
            // The graphics lock must remain available while the coroutine waits.
            let window = manager
                .with_lvgl(|access| manager.get_window_identifier(access, 0))
                .await
                .unwrap();
            manager
                .with_lvgl(|access| manager.send_window_close_request(access, window))
                .await
                .unwrap();
        })
        .await
        .unwrap();

    assert_eq!(handle.join().await, 0, "line of the failed check");
    sender.join().await;
    task::yield_now().await;
    drop(unsafe { Box::from_raw(state) });
    drop(unsafe { Box::from_raw(heap) });
    assert_eq!(
        manager
            .with_lvgl(|access| manager.get_window_count(access))
            .await
            .unwrap(),
        0
    );
}
