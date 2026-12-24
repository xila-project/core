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
    reads: usize,
    protected: Option<u32>,
}

impl Flash {
    fn blank() -> Self {
        Self {
            bytes: vec![0xff; LAYOUT.end as usize],
            remaining: usize::MAX,
            reads: usize::MAX,
            protected: None,
        }
    }

    fn step(&mut self) -> Result<()> {
        self.remaining -= 1;
        if self.remaining == 0 {
            Err(Error::Storage)
        } else {
            Ok(())
        }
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
        self.bytes[offset as usize..(offset + BLOCK) as usize].fill(0xff);
        self.step()
    }

    fn program(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        assert!(offset >= LAYOUT.start && offset.is_multiple_of(16));
        assert!(bytes.len().is_multiple_of(16));
        for (index, unit) in bytes.as_chunks::<16>().0.iter().enumerate() {
            let start = offset as usize + index * 16;
            for (to, from) in self.bytes[start..].iter_mut().zip(unit) {
                assert_eq!(*to & from, *from);
                *to &= from;
            }
            self.step()?;
        }
        Ok(())
    }

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<()> {
        self.reads = self.reads.checked_sub(1).ok_or(Error::Storage)?;
        bytes.copy_from_slice(&self.bytes[offset as usize..][..bytes.len()]);
        Ok(())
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
    for chunk in bytes.chunks(256) {
        writer.write(chunk)?;
    }
    writer.verify(digest(bytes))?.activate()
}

#[test]
fn restart_after_each_erase_and_program() {
    let mut seed = Flash::blank();
    for stage in 0..3 {
        let run = |flash: &mut Flash| {
            let store = flash.open();
            let _reader = (stage != 0).then(|| store.acquire(1, digest(OLD)).unwrap());
            match stage {
                0 => install(&store, OLD),
                1 => install(&store, NEW),
                _ => store.retire(1).map(|_| 3),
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
            let published = cut == operations;
            let store = flash.open();
            let old = store.acquire(1, digest(OLD));
            let new = store.acquire(2, digest(NEW));
            let has_old = match stage {
                0 => published,
                1 => true,
                _ => !published,
            };
            let has_new = stage == 2 || (stage == 1 && published);
            assert_eq!(
                old.as_ref().map(|lease| lease.address).ok(),
                has_old.then_some(FIRST as usize)
            );
            assert_eq!(
                new.as_ref().map(|lease| lease.address).ok(),
                has_new.then_some((FIRST + BLOCK) as usize)
            );
            drop((old, new));
            if has_old && has_new {
                assert!(matches!(store.reserve(1), Err(Error::Full)));
            } else if !has_new {
                let available = if has_old { 2 } else { 3 };
                assert_eq!(
                    store.reserve(available * BLOCK).unwrap().offset(),
                    LAYOUT.end - available * BLOCK
                );
            } else {
                assert_eq!(store.reserve(BLOCK).unwrap().offset(), FIRST);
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
    let first = store.acquire(old, digest(OLD)).unwrap();
    let second = store.acquire(old, digest(OLD)).unwrap();
    let new = install(&store, NEW).unwrap();
    store.retire(old).unwrap();
    assert!(matches!(
        store.acquire(old, digest(OLD)),
        Err(Error::Missing)
    ));
    assert!(matches!(store.reserve(1), Err(Error::Full)));
    drop(first);
    assert!(matches!(store.reserve(1), Err(Error::Full)));
    drop(second);
    assert_eq!(store.reserve(BLOCK).unwrap().offset(), FIRST);
    assert_eq!(
        store.acquire(new, digest(NEW)).unwrap().length,
        NEW.len() as u32
    );
}

#[test]
fn fragmented_space_cannot_hold_an_update() {
    let mut flash = Flash::blank();
    let store = flash.open();
    let first = install(&store, OLD).unwrap();
    let middle = install(&store, OLD).unwrap();
    store.retire(first).unwrap();
    assert_eq!(install(&store, NEW), Err(Error::Full));
    assert_eq!(store.reserve(1).unwrap().offset(), FIRST);
    store.acquire(middle, digest(OLD)).unwrap();
}

#[test]
fn damaged_image_record_and_header_fail_closed() {
    let mut flash = Flash::blank();
    install(&flash.open(), OLD).unwrap();
    flash.bytes[FIRST as usize] ^= 1;
    assert!(matches!(
        flash.open().acquire(1, digest(OLD)),
        Err(Error::Digest)
    ));
    let bank = 2 * BLOCK as usize;
    for position in [bank, bank + 24, bank + 32 + 4] {
        let mut damaged = flash.clone();
        damaged.bytes[position] ^= 1;
        assert!(matches!(
            Store::open(&mut damaged, LAYOUT),
            Err(Error::Corrupt)
        ));
    }
}

async fn pause() {
    let mut pending = true;
    std::future::poll_fn(|context| {
        if std::mem::take(&mut pending) {
            context.waker().wake_by_ref();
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
            let _lease = store.acquire(old, digest(OLD)).unwrap();
            let mut writer = store.reserve(NEW.len() as u32).unwrap();
            assert!(matches!(store.reserve(1), Err(Error::Busy)));
            for chunk in NEW.chunks(256) {
                pause().await;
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
        store.acquire(old, digest(OLD)).unwrap();
        store.retire(old).unwrap();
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
    let acquire = || store.acquire(generation, digest(OLD));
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
    assert!(matches!(
        Store::open(
            &mut flash,
            Layout {
                identifier: 4,
                ..LAYOUT
            }
        ),
        Err(Error::Corrupt)
    ));
    flash.open().acquire(1, digest(OLD)).unwrap();
}

#[test]
fn failed_readback_does_not_publish() {
    let mut flash = Flash::blank();
    flash.reads = 2; // The two bank headers.
    assert_eq!(install(&flash.open(), OLD), Err(Error::Storage));
    flash.reads = usize::MAX;
    assert_eq!(flash.open().reserve(3 * BLOCK).unwrap().offset(), FIRST);
}
