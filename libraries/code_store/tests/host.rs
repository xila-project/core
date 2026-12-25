use code_store::Check::{Always, FirstUse};
use code_store::{Backend, Digest, Error, Layout, Result, Store};
use sha2::{Digest as _, Sha256};
use std::task::{Context, Poll, Waker};

const BLOCK: u32 = 4096;
const LAYOUT: Layout = Layout {
    identifier: 42,
    start: BLOCK,
    end: 6 * BLOCK,
};
const FIRST: u32 = 3 * BLOCK;
const OLD: &[u8] = b"previous image";
const NEW: &[u8] = &[0x35; 4099];

#[derive(Clone)]
struct Flash {
    bytes: Vec<u8>,
    remaining: usize,
    /// The bits, by position, that the last operation before the cut still changes.
    tear: fn(usize) -> u8,
    reads: usize,
    protected: Option<u32>,
    /// An extent block was erased and nothing was programmed since.
    erased: bool,
}

impl Flash {
    fn blank() -> Self {
        Self {
            bytes: vec![0xff; LAYOUT.end as usize],
            remaining: usize::MAX,
            tear: |_| 0xff,
            reads: usize::MAX,
            protected: None,
            erased: false,
        }
    }

    fn step(&mut self, offset: usize, size: usize, value: impl Fn(usize) -> u8) -> Result<()> {
        self.remaining -= 1;
        let cut = self.remaining == 0;
        for (index, byte) in self.bytes[offset..][..size].iter_mut().enumerate() {
            let changed = if cut { (self.tear)(index) } else { 0xff };
            *byte = *byte & !changed | value(index) & changed;
        }
        (!cut).then_some(()).ok_or(Error::Storage)
    }

    fn open(&mut self) -> Store<'_> {
        Store::open(self, LAYOUT).unwrap()
    }
}

impl Backend for Flash {
    fn erase_size(&self) -> u32 {
        BLOCK
    }
    fn program_size(&self) -> u32 {
        16
    }

    fn erase(&mut self, offset: u32) -> Result<()> {
        assert!(offset >= LAYOUT.start && offset.is_multiple_of(BLOCK));
        assert_ne!(Some(offset), self.protected);
        self.step(offset as usize, BLOCK as usize, |_| 0xff)?;
        // The caller gets control between two erases of an extent.
        assert!(offset < FIRST || !std::mem::replace(&mut self.erased, true));
        Ok(())
    }

    fn program(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        assert!(offset >= LAYOUT.start && offset.is_multiple_of(16));
        assert!(bytes.len().is_multiple_of(16));
        self.erased = false;
        for (index, unit) in bytes.as_chunks::<16>().0.iter().enumerate() {
            let start = offset as usize + index * 16;
            assert_eq!(self.bytes[start..][..16], [0xff; 16]);
            self.step(start, 16, |index| unit[index])?;
        }
        Ok(())
    }

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<()> {
        if offset >= FIRST {
            self.reads = self.reads.checked_sub(1).ok_or(Error::Storage)?;
        }
        bytes.copy_from_slice(&self.bytes[offset as usize..][..bytes.len()]);
        Ok(())
    }

    fn mapped(&self, offset: u32, length: u32) -> Result<&[u8]> {
        Ok(&self.bytes[offset as usize..][..length as usize])
    }

    fn execution_address(&self, offset: u32) -> Result<usize> {
        Ok(offset as usize)
    }
}

fn digest(bytes: &[u8]) -> Digest {
    Digest::decode(1, &Sha256::digest(bytes)).unwrap()
}

fn install(store: &Store, bytes: &[u8]) -> Result<u32> {
    let mut writer = store.reserve(bytes.len() as u32)?;
    // One chunk of a long image crosses into the second block.
    for chunk in bytes.chunks(48) {
        writer.write(chunk)?;
    }
    writer.verify(digest(bytes))?.activate()
}

#[test]
fn restart_after_each_erase_and_program() {
    restart(|_| 0xff, true);
}

#[test]
fn restart_after_each_torn_erase_and_program() {
    restart(|index| if index < 4 { 0xff } else { 0 }, false);
    restart(|index| if index < 8 { 0xff } else { 0 }, false);
    // One bit of a seal byte, of the header body, and of each byte.
    restart(|index| u8::from(index == 5), false);
    restart(|index| u8::from(index == 20), false);
    restart(|_| 0x40, false);
}

/// `seals` tells whether the last operation before a cut still completes.
fn restart(tear: fn(usize) -> u8, seals: bool) {
    let mut seed = Flash::blank();
    seed.tear = tear;
    // A cut erase of a used block leaves a mix of old and erased bits.
    seed.bytes[FIRST as usize..].fill(0);
    for stage in 0..3 {
        let run = |flash: &mut Flash| {
            let store = flash.open();
            let _reader = (stage != 0).then(|| store.acquire(1, digest(OLD), FirstUse).unwrap());
            match stage {
                0 => install(&store, OLD),
                1 => install(&store, NEW),
                _ => store.retire(1, digest(OLD)).map(|_| 3),
            }
        };
        let mut complete = seed.clone();
        assert_eq!(run(&mut complete), Ok(stage + 1));
        let operations = usize::MAX - complete.remaining;
        assert_eq!(operations, [9, 270, 11][stage as usize]);
        for cut in 1..=operations {
            let mut flash = seed.clone();
            flash.remaining = cut;
            assert_eq!(run(&mut flash), Err(Error::Storage));
            assert_eq!(flash.remaining, 0);
            flash.remaining = usize::MAX;
            flash.protected = None;
            let published = seals && cut == operations;
            let store = flash.open();
            let old = store.acquire(1, digest(OLD), FirstUse);
            let new = store.acquire(2, digest(NEW), FirstUse);
            let has_old = match stage {
                0 => published,
                1 => true,
                _ => !published,
            };
            let has_new = stage == 2 || (stage == 1 && published);
            let first = FIRST as usize;
            assert_eq!(old.ok().map(|l| l.address), has_old.then_some(first));
            let second = first + BLOCK as usize;
            assert_eq!(new.ok().map(|l| l.address), has_new.then_some(second));
            if has_old && has_new {
                assert!(matches!(store.reserve(1), Err(Error::Full)));
            } else if !has_new {
                let size = if has_old { 2 * BLOCK } else { 3 * BLOCK };
                assert_eq!(store.reserve(size).unwrap().offset(), LAYOUT.end - size);
            } else {
                assert_eq!(store.reserve(BLOCK).unwrap().offset(), FIRST);
            }
            if !published {
                assert_eq!(run(&mut flash), Ok(stage + 1));
            }
        }
        seed = complete;
        seed.remaining = usize::MAX;
        seed.protected = Some(FIRST);
    }
}

#[test]
fn two_readers_pin_a_retired_generation() {
    let mut flash = Flash::blank();
    let store = flash.open();
    let old = install(&store, OLD).unwrap();
    let acquire = || store.acquire(old, digest(OLD), FirstUse);
    let first = acquire().unwrap();
    let second = acquire().unwrap();
    let new = install(&store, NEW).unwrap();
    store.retire(old, digest(OLD)).unwrap();
    assert_eq!(acquire().err(), Some(Error::Missing));
    assert!(matches!(store.reserve(1), Err(Error::Full)));
    drop(first);
    assert!(matches!(store.reserve(1), Err(Error::Full)));
    drop(second);
    assert_eq!(store.reserve(BLOCK).unwrap().offset(), FIRST);
    let lease = store.acquire(new, digest(NEW), FirstUse).unwrap();
    assert_eq!(lease.length, NEW.len() as u32);
}

#[test]
fn fragmented_space_cannot_hold_an_update() {
    let mut flash = Flash::blank();
    let store = flash.open();
    let first = install(&store, OLD).unwrap();
    let middle = install(&store, OLD).unwrap();
    store.retire(first, digest(OLD)).unwrap();
    assert_eq!(install(&store, NEW), Err(Error::Full));
    assert_eq!(store.reserve(1).unwrap().offset(), FIRST);
    store.acquire(middle, digest(OLD), FirstUse).unwrap();
}

#[test]
fn damaged_image_record_and_header_fail_closed() {
    let mut flash = Flash::blank();
    install(&flash.open(), OLD).unwrap();
    flash.bytes[FIRST as usize] ^= 1;
    let error = flash.open().acquire(1, digest(OLD), FirstUse).err();
    assert_eq!(error, Some(Error::Digest));
    let bank = 2 * BLOCK as usize;
    let positions = [bank, bank + 24, bank + 32 + 4];
    for position in positions {
        let mut damaged = flash.clone();
        damaged.bytes[position] ^= 2;
        assert_eq!(
            Store::open(&mut damaged, LAYOUT).err(),
            Some(Error::Corrupt)
        );
    }

    // The second commit retires the image. Another image reuses its extent.
    let store = flash.open();
    store.retire(1, digest(OLD)).unwrap();
    store.reserve(BLOCK).unwrap().write(&[7; 16]).unwrap();
    for position in positions {
        let mut damaged = flash.clone();
        damaged.bytes[position - BLOCK as usize] ^= 2;
        let store = damaged.open();
        let error = store.acquire(1, digest(OLD), FirstUse).err();
        assert_eq!(error, Some(Error::Digest));
        assert_eq!(install(&store, NEW), Ok(2));
        damaged.open().acquire(2, digest(NEW), FirstUse).unwrap();
    }
}

async fn pause() {
    let mut pending = true;
    std::future::poll_fn(|context| {
        context.waker().wake_by_ref();
        if std::mem::take(&mut pending) {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await
}

#[test]
fn cancel_at_every_suspension() {
    for cancel in 0.. {
        let mut flash = Flash::blank();
        let store = flash.open();
        let old = install(&store, OLD).unwrap();
        let mut update = Box::pin(async {
            let _lease = store.acquire(old, digest(OLD), FirstUse).unwrap();
            let mut writer = store.reserve(NEW.len() as u32).unwrap();
            assert!(matches!(store.reserve(1), Err(Error::Busy)));
            for chunk in NEW.chunks(256) {
                pause().await;
                // Launches continue, but a retirement would change the journal.
                drop(store.acquire(old, digest(OLD), Always).unwrap());
                assert_eq!(store.retire(old, digest(OLD)), Err(Error::Busy));
                writer.write(chunk).unwrap();
            }
            let staged = writer.verify(digest(NEW)).unwrap();
            pause().await;
            staged.activate().unwrap()
        });
        let mut context = Context::from_waker(Waker::noop());
        if (0..cancel).any(|_| update.as_mut().poll(&mut context).is_ready()) {
            break;
        }
        drop(update);
        store.acquire(old, digest(OLD), FirstUse).unwrap();
        store.retire(old, digest(OLD)).unwrap();
        assert_eq!(store.reserve(3 * BLOCK).unwrap().offset(), FIRST);
    }
}

#[test]
fn incomplete_and_unverified_writes_release_the_reservation() {
    let mut flash = Flash::blank();
    let store = flash.open();
    assert!(matches!(store.reserve(u32::MAX), Err(Error::Length)));
    assert!(matches!(store.reserve(0), Err(Error::Length)));
    let mut writer = store.reserve(17).unwrap();
    assert_eq!(writer.write(&[0; 18]), Err(Error::Length));
    assert_eq!(writer.write(&[0; 1]), Err(Error::Length));
    assert!(matches!(writer.verify(digest(OLD)), Err(Error::Length)));
    let mut writer = store.reserve(OLD.len() as u32).unwrap();
    writer.write(OLD).unwrap();
    assert!(matches!(writer.verify(digest(NEW)), Err(Error::Digest)));
    assert_eq!(Digest::decode(2, &[0; 32]), Err(Error::Digest));
    assert_eq!(Digest::decode(1, &[]), Err(Error::Digest));
    assert_eq!(store.reserve(3 * BLOCK).unwrap().offset(), FIRST);
}

#[test]
fn reader_count_cannot_wrap() {
    let mut flash = Flash::blank();
    let store = flash.open();
    let generation = install(&store, OLD).unwrap();
    let acquire = || store.acquire(generation, digest(OLD), FirstUse);
    let leases: Vec<_> = (0..255).map(|_| acquire().unwrap()).collect();
    assert!(matches!(acquire(), Err(Error::Busy)));
    std::thread::scope(|scope| {
        scope.spawn(move || drop(leases));
    });
    acquire().unwrap();
}

#[test]
fn lost_commit_acknowledgement_requires_recovery() {
    let mut flash = Flash::blank();
    flash.remaining = 9;
    {
        let store = flash.open();
        assert_eq!(install(&store, OLD), Err(Error::Storage));
        assert!(matches!(store.reserve(1), Err(Error::Storage)));
    }
    let mut wrong = LAYOUT;
    wrong.identifier += 1;
    assert_eq!(Store::open(&mut flash, wrong).err(), Some(Error::Corrupt));
    flash.open().acquire(1, digest(OLD), FirstUse).unwrap();
}

#[test]
fn failed_readback_does_not_publish() {
    let mut flash = Flash::blank();
    flash.reads = 0;
    assert_eq!(install(&flash.open(), OLD), Err(Error::Storage));
    flash.reads = usize::MAX;
    assert_eq!(flash.open().reserve(3 * BLOCK).unwrap().offset(), FIRST);
}

#[test]
fn remember_only_successful_checks_of_this_generation() {
    let mut flash = Flash::blank();
    let expected = digest(OLD);
    install(&flash.open(), OLD).unwrap();
    flash.reads = 1;
    let store = flash.open();
    let acquire = |check| store.acquire(1, expected, check);
    acquire(FirstUse).unwrap();
    acquire(FirstUse).unwrap();
    assert_eq!(acquire(Always).err(), Some(Error::Storage));
    assert_eq!(acquire(FirstUse).err(), Some(Error::Storage));
}

#[test]
fn reuse_the_last_slot_after_retirement() {
    let mut flash = Flash::blank();
    let end = FIRST + 33 * BLOCK;
    flash.bytes.resize(end as usize, 0xff);
    flash.reads = 34; // 33 writes and the first acquisition.
    let store = Store::open(&mut flash, Layout { end, ..LAYOUT }).unwrap();
    for _ in 0..32 {
        install(&store, OLD).unwrap();
    }
    assert_eq!(install(&store, OLD), Err(Error::Full));
    let last = store.acquire(32, digest(OLD), FirstUse).unwrap();
    store.retire(32, digest(OLD)).unwrap();
    assert_eq!(install(&store, OLD), Err(Error::Full));
    drop(last);
    let new = install(&store, OLD).unwrap();
    let error = store.acquire(new, digest(OLD), FirstUse).err();
    assert_eq!(error, Some(Error::Storage));
}

#[test]
fn retire_a_damaged_image_with_its_recorded_digest() {
    let mut flash = Flash::blank();
    flash.reads = 1; // The check before the activation. A retirement reads no image.
    let generation = install(&flash.open(), OLD).unwrap();
    flash.bytes[FIRST as usize] ^= 1;
    let store = flash.open();
    assert_eq!(store.retire(generation, digest(NEW)), Err(Error::Digest));
    store.retire(generation, digest(OLD)).unwrap();
    let again = store.retire(generation, digest(OLD));
    assert_eq!(again, Err(Error::Missing));
    assert_eq!(store.reserve(3 * BLOCK).unwrap().offset(), FIRST);
}

#[test]
fn list_the_active_images_by_generation() {
    let (old, new) = (digest(OLD), digest(NEW));
    let mut flash = Flash::blank();
    let list = |store: &Store| {
        let mut images = Vec::new();
        while let Some(image) = store
            .next_active(images.last().map_or(0, |(generation, _)| *generation))
            .unwrap()
        {
            images.push(image);
        }
        images
    };
    let store = flash.open();
    assert_eq!(list(&store), []);
    install(&store, OLD).unwrap();
    install(&store, NEW).unwrap();
    store.retire(1, old).unwrap();
    assert_eq!(list(&store), [(2, new)]);

    // A damaged newest bank returns the retired image.
    let mut damaged = flash.clone();
    damaged.bytes[(LAYOUT.start + BLOCK) as usize + 24] ^= 2;
    assert_eq!(list(&damaged.open()), [(1, old), (2, new)]);

    // The new image uses the first slot again.
    let store = flash.open();
    install(&store, OLD).unwrap();
    assert_eq!(list(&store), [(2, new), (4, old)]);
}

#[test]
fn a_record_with_another_version_or_a_reserved_byte_fails_closed() {
    let mut flash = Flash::blank();
    install(&flash.open(), OLD).unwrap();
    let record = 2 * BLOCK as usize + 32;
    assert_eq!(flash.bytes[record + 13], 1);
    for offset in [13, 14, 53, 59] {
        let mut other = flash.clone();
        other.bytes[record + offset] ^= 2;
        // A correct CRC-32: only the changed byte can refuse the record.
        let mut check = !0_u32;
        for &byte in &other.bytes[record..record + 60] {
            check ^= u32::from(byte);
            for _ in 0..8 {
                check = (check >> 1) ^ (0xedb8_8320 & (check & 1).wrapping_neg());
            }
        }
        other.bytes[record + 60..record + 64].copy_from_slice(&(!check).to_le_bytes());
        let error = Store::open(&mut other, LAYOUT).err();
        assert_eq!(error, Some(Error::Corrupt), "{offset}");
    }
}
