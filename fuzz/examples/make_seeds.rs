//! Write the seed corpus of every fuzz target to `<seeds-root>/<target>/`.
//!
//! The seeds are the inputs of the unit tests, plus generated binary inputs:
//! ELF images for each loader class, a master boot record, a LittleFS image
//! with files and directories, crash records and DNS responses.
//!
//! Usage: `cargo run --release --example make_seeds -- <seeds-root>`.

use std::{fs, path::Path};

use crash::{Architecture, BuildIdentifier, Header, Limits, RecordKind, ResetReason, Writer};
use file_system::{
    AccessFlags, Attributes, BaseOperations, Context, DirectSynchronousOperations,
    FileSystemOperations, MemoryDevice, SynchronousOperations,
    mbr::{Mbr, PartitionKind, XILA_DISK_SIGNATURE},
};

testing_support::instantiate_global_allocator!();

fn write(root: &Path, target: &str, name: &str, bytes: &[u8]) {
    let directory = root.join(target);
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join(name), bytes).unwrap();
}

fn write_all<'a>(root: &Path, target: &str, seeds: impl IntoIterator<Item = &'a [u8]>) {
    for (index, seed) in seeds.into_iter().enumerate() {
        write(root, target, &format!("seed-{index:03}"), seed);
    }
}

fn main() {
    let root = std::env::args()
        .nth(1)
        .expect("usage: make_seeds <seeds-root>");
    let root = Path::new(&root);

    http(root);
    native_loader(root);
    time_zone(root);
    configuration(root);
    accounts(root);
    debug_protocol(root);
    console_protocol(root);
    path(root);
    mbr(root);
    little_fs(root);
    crash_record(root);
    dns_response(root);
}

const HTTP_WIRES: &[&[u8]] = &[
    b"HTTP/1.1 200\r\ncOnTeNt-LeNgTh: 5\r\n\r\na\0bc\0",
    b"HTTP/1.0 200 OK\r\n\r\nabcdef",
    b"HTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 999\r\n\r\nA;foo=bar\r\n0123456789\r\n1\r\nx\r\n0\r\nX-Trailer: ignored\r\n\r\n",
    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nA;foo=bar\r\n0123456789\r\n1\r\nx\r\n0\r\nX-Trailer: ignored\r\n\r\n",
    b"HTTP/1.1 204 No Content\r\nContent-Length: 100\r\n\r\n",
    b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\na",
    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n0\r\n",
    b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n",
    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, chunked\r\n\r\n5 ; name=value\r\nhello\r\n0\r\n\r\n",
    b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n",
];

fn http(root: &Path) {
    let mut framing = Vec::new();
    for (index, wire) in HTTP_WIRES.iter().enumerate() {
        let mut seed = vec![(index as u8) << 1];
        seed.extend_from_slice(wire);
        framing.push(seed);
    }
    write_all(root, "http_framing", framing.iter().map(Vec::as_slice));
    let mut response: Vec<&[u8]> = HTTP_WIRES.to_vec();
    response.extend([
        b"https://example.com/path/to/resource".as_slice(),
        b"http://example.com",
    ]);
    write_all(root, "http_response", response);
    let requests = [
        b"\0GET / HTTP/1.1\r\nHost: board\r\n\r\n".as_slice(),
        b"\0HEAD / HTTP/1.0\r\nConnection: keep-alive\r\n\r\nabc".as_slice(),
        b"\0POST / HTTP/1.1\r\nHost: board\r\nContent-Length: 3\r\nExpect: 100-continue\r\n\r\nabc"
            .as_slice(),
        b"\0POST / HTTP/1.1\r\nHost: board\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"
            .as_slice(),
        b"\0POST / HTTP/1.0\r\nContent-Length: 3\r\nContent-Length: 4\r\n\r\n".as_slice(),
    ];
    write_all(root, "http_server", requests);
}

/// One ELF class of the loader.
struct ElfClass {
    name: &'static str,
    word: usize,
    machine: u16,
    relative: u32,
    flags: u32,
    thumb: bool,
}

const ELF_CLASSES: &[ElfClass] = &[
    ElfClass {
        name: "x86_64",
        word: 8,
        machine: 62,
        relative: 8,
        flags: 0,
        thumb: false,
    },
    ElfClass {
        name: "arm",
        word: 4,
        machine: 40,
        relative: 23,
        flags: 0x0500_0400,
        thumb: true,
    },
    ElfClass {
        name: "riscv32",
        word: 4,
        machine: 243,
        relative: 3,
        flags: 1,
        thumb: false,
    },
    ElfClass {
        name: "xtensa",
        word: 4,
        machine: 94,
        relative: 5,
        flags: 0,
        thumb: false,
    },
];

const ELF_FILE: usize = 0x200;
const ELF_DYNAMIC: usize = 0x120;
const ELF_RELOCATIONS: usize = 0x190;
const ELF_SLOT: usize = 0x1b0;
const ELF_NOTE: usize = 0x1c0;

/// The unit-test fixture of the loader: a text segment, a data segment, a
/// dynamic segment with one relative relocation, and a `XILA` ABI note.
fn elf(class: &ElfClass, rela: bool) -> Vec<u8> {
    let word = class.word;
    let wide = word == 8;
    let header_size = if wide { 64 } else { 52 };
    let program_size = if wide { 56 } else { 32 };
    let flags_at = 24 + 3 * word;
    let (offset_at, file_size_at, memory_size_at, align_at) = if wide {
        (8, 32, 40, 48)
    } else {
        (4, 16, 20, 28)
    };
    let mut elf = vec![0; ELF_FILE];
    let put = |elf: &mut Vec<u8>, at: usize, value: usize| {
        elf[at..at + word].copy_from_slice(&(value as u64).to_le_bytes()[..word]);
    };
    elf[..4].copy_from_slice(b"\x7fELF");
    elf[4] = if wide { 2 } else { 1 };
    elf[5] = 1;
    elf[6] = 1;
    elf[16..18].copy_from_slice(&3u16.to_le_bytes());
    elf[18..20].copy_from_slice(&class.machine.to_le_bytes());
    elf[20..24].copy_from_slice(&1u32.to_le_bytes());
    put(&mut elf, 24, 0x100 | usize::from(class.thumb));
    put(&mut elf, 24 + word, header_size);
    elf[flags_at..flags_at + 4].copy_from_slice(&class.flags.to_le_bytes());
    elf[flags_at + 4..flags_at + 6].copy_from_slice(&(header_size as u16).to_le_bytes());
    elf[flags_at + 6..flags_at + 8].copy_from_slice(&(program_size as u16).to_le_bytes());
    elf[flags_at + 8..flags_at + 10].copy_from_slice(&4u16.to_le_bytes());

    let dynamic_size = 5 * 2 * word;
    for (index, (kind, program_flags, offset, size, memory, align)) in [
        (1u32, 5u32, 0, 0x110, 0x110, 16),
        (1, 6, ELF_DYNAMIC, 0xc0, 0xe0, 16),
        (2, 6, ELF_DYNAMIC, dynamic_size, dynamic_size, 16),
        (4, 4, ELF_NOTE, 24, 24, 4),
    ]
    .into_iter()
    .enumerate()
    {
        let header = header_size + index * program_size;
        elf[header..header + 4].copy_from_slice(&kind.to_le_bytes());
        let program_flags_at = header + if wide { 4 } else { 24 };
        elf[program_flags_at..program_flags_at + 4].copy_from_slice(&program_flags.to_le_bytes());
        for (field, value) in [
            (offset_at, offset),
            (offset_at + word, offset),
            (file_size_at, size),
            (memory_size_at, memory),
            (align_at, align),
        ] {
            put(&mut elf, header + field, value);
        }
    }

    let entry_size = if rela { 3 * word } else { 2 * word };
    let tag = if rela { 7 } else { 17 };
    for (index, (tag, value)) in [
        (tag, ELF_RELOCATIONS),
        (tag + 1, entry_size),
        (tag + 2, entry_size),
    ]
    .into_iter()
    .enumerate()
    {
        put(&mut elf, ELF_DYNAMIC + index * 2 * word, tag);
        put(&mut elf, ELF_DYNAMIC + index * 2 * word + word, value);
    }
    put(&mut elf, ELF_RELOCATIONS, ELF_SLOT);
    put(&mut elf, ELF_RELOCATIONS + word, class.relative as usize);
    put(
        &mut elf,
        if rela {
            ELF_RELOCATIONS + 2 * word
        } else {
            ELF_SLOT
        },
        0x100,
    );

    let version = xila_version::RUNNING.packed();
    for (index, value) in [5u32, 4, 1].into_iter().enumerate() {
        elf[ELF_NOTE + 4 * index..ELF_NOTE + 4 * index + 4].copy_from_slice(&value.to_le_bytes());
    }
    elf[ELF_NOTE + 12..ELF_NOTE + 20].copy_from_slice(b"XILA\0\0\0\0");
    elf[ELF_NOTE + 20..ELF_NOTE + 24].copy_from_slice(&version.to_le_bytes());
    elf
}

/// A 32-bit image with a section header table that holds one
/// `.riscv.attributes` section with `Tag_RISCV_arch`, as the unit tests build
/// it. Devices require this section in RISC-V images.
fn with_riscv_attributes(mut elf: Vec<u8>, architecture: &[u8]) -> Vec<u8> {
    let section = ELF_FILE + 40;
    let attributes = section + 40;
    let size = 20 + architecture.len() + 1;
    elf.resize(attributes + size, 0);
    let put = |elf: &mut Vec<u8>, at: usize, value: u32| {
        elf[at..at + 4].copy_from_slice(&value.to_le_bytes());
    };
    put(&mut elf, 32, ELF_FILE as u32);
    elf[46..48].copy_from_slice(&40u16.to_le_bytes());
    elf[48..50].copy_from_slice(&2u16.to_le_bytes());
    put(&mut elf, section + 4, 0x7000_0003);
    put(&mut elf, section + 16, attributes as u32);
    put(&mut elf, section + 20, size as u32);
    elf[attributes] = b'A';
    put(&mut elf, attributes + 1, (size - 1) as u32);
    elf[attributes + 5..attributes + 11].copy_from_slice(b"riscv\0");
    elf[attributes + 11] = 1;
    put(&mut elf, attributes + 12, (size - 11) as u32);
    elf[attributes + 16..attributes + 19].copy_from_slice(&[4, 16, 5]);
    elf[attributes + 19..attributes + 19 + architecture.len()].copy_from_slice(architecture);
    elf
}

/// A 32-bit image with a section header table that holds a `.shstrtab` and a
/// `.xtensa.info` note with the windowed call ABI and PC-relative literals, as
/// the unit tests build it. Devices require this note in Xtensa images.
fn with_xtensa_configuration(mut elf: Vec<u8>) -> Vec<u8> {
    const NAMES: &[u8] = b"\0.shstrtab\0.xtensa.info\0";
    const NOTE: &[u8] =
        b"\x0c\0\0\0\x20\0\0\0\x01\0\0\0Xtensa_Info\0USE_ABSOLUTE_LITERALS=0\nABI=0\n\0\0";
    let names = ELF_FILE + 160;
    let note = ELF_FILE + 184;
    elf.resize(ELF_FILE + 240, 0);
    let put = |elf: &mut Vec<u8>, at: usize, value: u32| {
        elf[at..at + 4].copy_from_slice(&value.to_le_bytes());
    };
    put(&mut elf, 32, ELF_FILE as u32);
    elf[46..52].copy_from_slice(&[40, 0, 3, 0, 1, 0]);
    for (index, section) in [
        [1, 3, 0, 0, names, NAMES.len()],
        [11, 7, 0, 0, note, NOTE.len()],
    ]
    .into_iter()
    .enumerate()
    {
        for (field, value) in section.into_iter().enumerate() {
            put(
                &mut elf,
                ELF_FILE + (index + 1) * 40 + field * 4,
                value as u32,
            );
        }
    }
    elf[names..names + NAMES.len()].copy_from_slice(NAMES);
    elf[note..note + NOTE.len()].copy_from_slice(NOTE);
    elf
}

fn native_loader(root: &Path) {
    for class in ELF_CLASSES {
        for rela in [true, false] {
            let name = format!("{}-{}", class.name, if rela { "rela" } else { "rel" });
            let image = elf(class, rela);
            if class.name == "riscv32" {
                let attributes =
                    with_riscv_attributes(image.clone(), b"rv32i2p1_m2p0_c2p0_zmmul1p0");
                write(
                    root,
                    "native_loader",
                    &format!("{name}-attributes"),
                    &attributes,
                );
            }
            if class.name == "xtensa" {
                let configured = with_xtensa_configuration(image.clone());
                write(
                    root,
                    "native_loader",
                    &format!("{name}-configuration"),
                    &configured,
                );
            }
            write(root, "native_loader", &name, &image);
        }
    }
}

fn time_zone(root: &Path) {
    let mut strings: Vec<&str> = vec![
        "UTC0",
        "CET-1CEST,M3.5.0,M10.5.0/3",
        "<+03>-3",
        "EST5EDT",
        "AEST-10AEDT,M10.1.0,M4.1.0/3",
        "IST-2IDT,M3.4.4/26,M10.5.0",
        "<-03>3<-02>,M3.5.0/-2,M10.5.0/-1",
        "EST5EDT,0/0,J365/25",
        "XXX3EDT4,J1/0,J365/25",
        "NZST-12:00:00NZDT-13:00:00,M10.1.0,M3.3.0",
    ];
    for index in 0..time_zone::iana::zone_count() {
        if let Some(string) =
            time_zone::iana::zone_name(index).and_then(time_zone::iana::time_zone_string)
            && !strings.contains(&string)
        {
            strings.push(string);
        }
    }
    // 2026-03-29T01:30:00Z, near a daylight saving change in Europe.
    let instant = 1_774_747_800i64.to_le_bytes();
    let seeds: Vec<Vec<u8>> = strings
        .iter()
        .map(|string| [instant.as_slice(), string.as_bytes()].concat())
        .collect();
    write_all(root, "time_zone", seeds.iter().map(Vec::as_slice));
}

fn configuration(root: &Path) {
    write_all(
        root,
        "local_time_configuration",
        [
            br#"{"name":"Europe/Paris","time_zone":"CET-1CEST,M3.5.0,M10.5.0/3"}"#.as_slice(),
            br#"{"time_zone":"UTC0","$schema":"x"}"#,
            br#"{"name":"Not a name!","time_zone":"JST-9"}"#,
            br#"{"name":"Europe/Paris"}"#,
            br#"{"time_zone":"bad"}"#,
        ],
    );
    write_all(
        root,
        "sntp_configuration",
        [
            br#"{"$schema": "https://example.invalid/sntp.schema.json"}"#.as_slice(),
            br#"{"servers": ["pool.ntp.org", "time.example.com", "192.0.2.1"], "resync_interval_seconds": 3600}"#,
            br#"{"resync_interval_seconds": 999999999}"#,
            br#"{"servers": []}"#,
            br#"{"servers": ["a", "b", "c", "d"]}"#,
            br#"{"servers": "pool.ntp.org"}"#,
        ],
    );
    write_all(
        root,
        "multicast_dns_configuration",
        [
            br#"{"$schema": "https://example.invalid/multicast_dns.schema.json"}"#.as_slice(),
            br#"{"enabled": true, "host_name": "kitchen-2"}"#,
            br#"{"enabled": false}"#,
            br#"{"host_name": "-invalid"}"#,
            br#"{"enabled": "yes"}"#,
        ],
    );
}

fn accounts(root: &Path) {
    write_all(
        root,
        "account_records",
        [
            br#"{"identifier":42,"name":"bob","primary_group":1000,"hash":"h","salt":"s"}"#.as_slice(),
            br#"{"version":1,"identifier":42,"name":"bob","primary_group":1000,"home":"/users/robert","hash":"h","salt":"s"}"#,
            br#"{"version":1,"identifier":42,"name":"bob","primary_group":1000,"home":"/users/../system","hash":"h","salt":"s"}"#,
            br#"{"version":2,"identifier":42,"name":"bob","primary_group":1000,"home":"/users/bob","hash":"h","salt":"s"}"#,
            br#"{"identifier":1000,"name":"administrators","users":[0,1000,1001]}"#,
        ],
    );
}

fn console_protocol(root: &Path) {
    use console_protocol::{
        EntryKind, FailureCode, MAXIMUM_LINE, Message, Password, Services, SessionState, VERSION,
        debugging::Request, encode_frame, property,
    };
    let password = String::from_utf8((b'a'..=b'h').collect()).expect("letters are valid text");
    let password = Password(&password);
    let messages = [
        Message::Hello {
            minimum_version: VERSION,
            maximum_version: VERSION,
        },
        Message::List { path: "/" },
        Message::WriteBegin {
            path: "/users/alice/file",
            size: 3,
            mode: Some(0o755),
        },
        Message::WriteData { data: b"abc" },
        Message::Run {
            path: "/applications/executables/hexdump",
            arguments: "-C\0/file",
        },
        Message::Failure {
            code: FailureCode::NotFound,
            text: "not found",
        },
        Message::Entry {
            kind: EntryKind::File,
            size: 3,
            name: "file",
        },
        Message::DebugRequest(Request::Screenshot),
        Message::Describe,
        Message::Authenticate {
            user_name: "alice",
            password,
        },
        Message::CreateFirstAccount {
            user_name: "alice",
            password,
        },
        Message::Enable,
        Message::Welcome {
            version: VERSION,
            state: SessionState::SignInRequired,
            maximum_data: 512,
            services: Services::default(),
        },
        Message::Property {
            identifier: property::BOARD,
            value: "esp32-generic",
        },
    ];
    for (index, message) in messages.iter().enumerate() {
        let mut line = [0; MAXIMUM_LINE];
        let length =
            encode_frame(index as u8 + 1, message, &mut line).expect("a seed message encodes");
        let mut seed = b"[INFO] log line\r\n".to_vec();
        seed.extend_from_slice(&line[..length]);
        write(root, "console_protocol", &format!("seed-{index:03}"), &seed);
    }
}

fn debug_protocol(root: &Path) {
    write_all(
        root,
        "debug_protocol",
        [
            br#"{"op":"diagnostics"}"#.as_slice(),
            br#"{"op":"capabilities"}"#,
            br#"{"op":"click","role":"button","name":"OK"}"#,
            br#"{"op":"click","text":"Settings","button":"A"}"#,
            br#"{"op":"pointer_click","x":10,"y":20}"#,
            br#"{"op":"screenshot","path":"/temporary/screenshot.rgba"}"#,
            br#"{"op":"ui_tree","max_elements":64,"max_depth":16}"#,
            br#"{"op":"pointer_button","state":"pressed"}"#,
            br#"{"op":"key","key":"Enter","state":"released"}"#,
            br#"{"op":"press_key","key":"Escape"}"#,
            br#"{"op":"text","text":"hello"}"#,
            br#"{"width":320,"height":240,"format":"rgba8888","payload_bytes":307200}"#,
        ],
    );
}

fn path(root: &Path) {
    write_all(
        root,
        "path",
        [
            b"/a/b/c".as_slice(),
            b"/a/./b/../c\0../d",
            b"a/./../b/c\0a",
            b"/system/accounts/users/bob\0/system",
            b"/users/bob/file.tar.gz\0.gz",
            b"/\0/",
            b"..\0.",
            b"/temporary//cache/\0temporary",
        ],
    );
}

fn mbr(root: &Path) {
    let mut legacy = [0u8; 512];
    legacy[440..444].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    legacy[446] = 0x80;
    legacy[450] = 0x83;
    legacy[454..458].copy_from_slice(&2048u32.to_le_bytes());
    legacy[458..462].copy_from_slice(&204_800u32.to_le_bytes());
    legacy[466] = 0x00;
    legacy[466 + 4] = 0x07;
    legacy[470..474].copy_from_slice(&206_848u32.to_le_bytes());
    legacy[474..478].copy_from_slice(&102_400u32.to_le_bytes());
    legacy[510..512].copy_from_slice(&[0x55, 0xAA]);
    write(root, "mbr", "legacy", &legacy);

    let disk = MemoryDevice::<512>::new(4096 * 512);
    Mbr::format_disk_with_signature_and_partition(&disk, XILA_DISK_SIGNATURE, PartitionKind::Xila)
        .unwrap();
    let mut sector = [0; 512];
    DirectSynchronousOperations::read_sync(&disk, &mut sector, 0).unwrap();
    write(root, "mbr", "xila", &sector);
}

fn little_fs(root: &Path) {
    const DEVICE_SIZE: usize = 32 * 512;
    let device = MemoryDevice::<512>::new_static(DEVICE_SIZE);
    let options = little_fs::Options::new(256);
    little_fs::FileSystem::format(device, options).unwrap();
    {
        let file_system = little_fs::FileSystem::new(device, options).unwrap();
        let attributes = Attributes::new();
        for directory in ["/system", "/system/accounts", "/users", "/users/bob"] {
            file_system
                .create_directory(file_system::Path::new(directory), &attributes)
                .unwrap();
        }
        for (path, content) in [
            ("/system/accounts/bob", br#"{"identifier":1000}"#.as_slice()),
            ("/users/bob/notes.txt", b"Remember to fuzz the parsers."),
            ("/empty", b""),
        ] {
            let path = file_system::Path::new(path);
            file_system.create_file(path, &attributes).unwrap();
            let mut context = Context::new_empty();
            file_system
                .lookup_file(&mut context, path, AccessFlags::READ_WRITE.into())
                .unwrap();
            SynchronousOperations::write_sync(&file_system, &mut context, content, 0).unwrap();
            BaseOperations::close(&file_system, &mut context).unwrap();
        }
    }
    let mut image = vec![0; DEVICE_SIZE];
    DirectSynchronousOperations::read_sync(device, &mut image, 0).unwrap();
    write(root, "little_fs", "formatted", &image);
}

fn crash_record(root: &Path) {
    let header = Header {
        task_name: "Shell",
        target_name: "wt32-sc01-plus",
        firmware_version: "0.1.0",
        program_counter: 0x1234_5678,
        core_identifier: 1,
        build_identifier: BuildIdentifier::GnuBuildIdentifier([7; 20]),
        ..Header::new(RecordKind::KernelPanic, Architecture::XtensaEsp32S3)
    };
    let mut slot = vec![0; 4096];
    let mut writer = Writer::new(&mut slot, &header, Limits::ESPRESSIF).unwrap();
    for frame in [0x4200_0000u64, 0x4200_1234, 0x4200_5678] {
        writer.push_frame(frame);
    }
    let record = writer
        .finish(
            format_args!("panicked at kernel.rs:12: {}", "oops"),
            &[1, 2, 3, 4],
            |log| {
                let tail = b"[ERROR] out of memory\n";
                log[..tail.len()].copy_from_slice(tail);
                Some(tail.len())
            },
        )
        .to_vec();
    // The harness reads the first byte as its repair control.
    write(
        root,
        "crash_record",
        "panic",
        &[[0u8].as_slice(), &record].concat(),
    );
    write(
        root,
        "crash_record",
        "panic-repaired",
        &[[3u8].as_slice(), &record].concat(),
    );

    let header = Header {
        reset_reason: ResetReason::Unknown,
        ..Header::new(RecordKind::WatchdogReset, Architecture::Riscv32)
    };
    let mut slot = vec![0; 1024];
    let writer = Writer::new(&mut slot, &header, Limits::ESPRESSIF).unwrap();
    let record = writer.finish(format_args!(""), &[], |_| None).to_vec();
    write(
        root,
        "crash_record",
        "watchdog",
        &[[3u8].as_slice(), &record].concat(),
    );
}

/// The DNS name `example.com` in wire format.
const EXAMPLE_NAME: &[u8] = b"\x07example\x03com\x00";

fn dns_message(query_type: u16, answers: &[(&[u8], u16, &[u8])]) -> Vec<u8> {
    let mut message = Vec::new();
    // The harness replaces the transaction identifier.
    message.extend_from_slice(&[0, 0, 0x81, 0x80, 0, 1]);
    message.extend_from_slice(&(answers.len() as u16).to_be_bytes());
    message.extend_from_slice(&[0, 0, 0, 0]);
    message.extend_from_slice(EXAMPLE_NAME);
    message.extend_from_slice(&query_type.to_be_bytes());
    message.extend_from_slice(&[0, 1]);
    for (name, kind, data) in answers {
        message.extend_from_slice(name);
        message.extend_from_slice(&kind.to_be_bytes());
        message.extend_from_slice(&[0, 1, 0, 0, 0x0e, 0x10]);
        message.extend_from_slice(&(data.len() as u16).to_be_bytes());
        message.extend_from_slice(data);
    }
    message
}

fn dns_response(root: &Path) {
    // A pointer to the question name at offset 12.
    let pointer: &[u8] = &[0xc0, 0x0c];
    let target = b"\x03www\x07example\x03net\x00";
    let seeds = [
        [
            &[0u8][..],
            &dns_message(1, &[(pointer, 1, &[93, 184, 216, 34])]),
        ]
        .concat(),
        [
            &[1u8][..],
            &dns_message(
                28,
                &[(
                    pointer,
                    28,
                    &[0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
                )],
            ),
        ]
        .concat(),
        [
            &[0u8][..],
            &dns_message(1, &[(pointer, 5, target), (target, 1, &[192, 0, 2, 1])]),
        ]
        .concat(),
        [
            &[0u8][..],
            &dns_message(
                1,
                &[
                    (EXAMPLE_NAME, 1, &[192, 0, 2, 2]),
                    (pointer, 1, &[192, 0, 2, 3]),
                ],
            ),
        ]
        .concat(),
    ];
    write_all(root, "dns_response", seeds.iter().map(Vec::as_slice));
    multicast_dns_message(root);
    multicast_dns_answer(root);
}

fn multicast_dns_answer(root: &Path) {
    let mut answer = vec![0u8, 0x12, 0x34, 0x84, 0, 0, 1, 0, 1, 0, 0, 0, 0];
    answer.extend_from_slice(b"\x0dhomeassistant\x05local\x00\x00\x01\x00\x01");
    answer.extend_from_slice(b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x0a\x00\x04\xc0\x00\x02\x07");
    write_all(root, "multicast_dns_answer", [answer.as_slice()]);
}

fn multicast_dns_message(root: &Path) {
    let mut query = vec![0u8, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    query.extend_from_slice(b"\x0bxila-010203\x05local\x00\x00\x01\x00\x01");
    let mut probe = vec![1u8, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0];
    probe.extend_from_slice(b"\x0bxila-010203\x05local\x00\x00\xff\x80\x01");
    probe.extend_from_slice(b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x78\x00\x04\xc0\x00\x02\x63");
    let mut conflict = vec![0u8, 0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    conflict.extend_from_slice(
        b"\x0bxila-010203\x05local\x00\x00\x01\x80\x01\x00\x00\x00\x78\x00\x04\xc0\x00\x02\x63",
    );
    // A question for the type with a known instance, and one for the instance.
    let mut services = vec![0u8, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0];
    services.extend_from_slice(b"\x05_http\x04_tcp\x05local\x00\x00\x0c\x00\x01");
    services.extend_from_slice(b"\x0bxila-010203\xc0\x0c\x00\x21\x00\x01");
    services.extend_from_slice(b"\xc0\x0c\x00\x0c\x00\x01\x00\x00\x00\x78\x00\x02\xc0\x22");
    write_all(
        root,
        "multicast_dns_message",
        [&query[..], &probe[..], &conflict[..], &services[..]],
    );
}
