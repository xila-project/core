#![no_main]

use file_system::{
    DirectSynchronousOperations, MemoryDevice,
    mbr::{Mbr, create_partition_device},
};
use libfuzzer_sys::fuzz_target;

/// Block size of the harness disk.
const BLOCK_SIZE: u32 = 512;
/// Size of the harness disk: 128 blocks.
const DISK_SIZE: usize = 128 * BLOCK_SIZE as usize;

// The master boot record reader on the first sector of a storage device. A
// parsed record validates, writes back to the same record, and each valid
// partition becomes a partition device that bounds reads and writes. The
// partition table is not checked against the disk size before
// `create_partition_device`, as in `Mbr::find_or_create_partition_with_signature`.
fuzz_target!(|data: &[u8]| {
    let Ok(mbr) = Mbr::from_bytes(data) else {
        return;
    };
    let _ = mbr.validate();
    let _ = mbr.to_string();
    if let Ok(bytes) = mbr.to_bytes() {
        assert_eq!(
            Mbr::from_bytes(&bytes).as_ref(),
            Ok(&mbr),
            "MBR round trip changed the record"
        );
    }

    let disk = MemoryDevice::<BLOCK_SIZE>::new(DISK_SIZE);
    // Positions inside the partition, taken from the bootstrap code area.
    let positions = mbr
        .bootstrap_code
        .chunks_exact(8)
        .take(4)
        .map(|chunk| u64::from_le_bytes(chunk.try_into().unwrap()) % (1 << 24));
    for (entry, position) in mbr.partitions.iter().zip(positions) {
        let Ok(partition) = create_partition_device(&disk, entry) else {
            continue;
        };
        let mut buffer = [0; BLOCK_SIZE as usize];
        let _ = partition.read_sync(&mut buffer, position);
        let _ = partition.write_sync(&buffer, position);
    }
});
