use super::{Words, get64};
use loom::{
    model,
    sync::{Arc, mpsc},
    thread,
};

const BUSY: usize = 0;
const IDLE: usize = 2;
const PERIOD_START: usize = 4;
const WORDS: usize = 6;

// Every 32-bit word changes. A mixed pair or a mixed snapshot must differ
// from both complete snapshots.
const PUBLISHED: [u64; 3] = [0x1_0000_0002, 0x3_0000_0004, 0x5_0000_0006];
const SAMPLE_TIME: u64 = 0x7_0000_0008;

fn update(words: &Words<WORDS>, at: u64) {
    words.set64(BUSY, PUBLISHED[0]);
    words.set64(IDLE, PUBLISHED[1]);
    words.set64(PERIOD_START, at);
}

fn values(words: [u32; WORDS]) -> [u64; 3] {
    [BUSY, IDLE, PERIOD_START].map(|index| get64(&words, index))
}

fn check_sequence_lock(timed: bool) {
    model(move || {
        let counters = Arc::new(Words::<WORDS>::new());
        let writer_counters = counters.clone();
        let writer = thread::spawn(move || {
            if timed {
                writer_counters.write_at(|| PUBLISHED[2], update);
            } else {
                writer_counters.write(|words| update(words, PUBLISHED[2]));
            }
        });

        let sample = if timed {
            let (words, at) = counters.read_at(|| SAMPLE_TIME);
            assert_eq!(at, SAMPLE_TIME);
            values(words)
        } else {
            values(counters.read())
        };
        assert!(
            sample == [0; 3] || sample == PUBLISHED,
            "torn sample {sample:x?}"
        );

        writer.join().unwrap();
        assert_eq!(values(counters.read()), PUBLISHED);
    });
}

#[test]
fn executor_sequence_lock_preserves_every_word() {
    check_sequence_lock(true);
}

#[test]
fn task_sequence_lock_preserves_every_word() {
    check_sequence_lock(false);
}

#[test]
fn reader_retries_an_in_progress_write() {
    model(|| {
        let counters = Arc::new(Words::<WORDS>::new());
        let (started, writing) = mpsc::channel();
        let writer_counters = counters.clone();
        let writer = thread::spawn(move || {
            writer_counters.write_at(
                || {
                    started.send(()).unwrap();
                    PUBLISHED[2]
                },
                update,
            );
        });
        // The odd sequence is visible. The reader must wait for the writer
        // or see the complete update if the writer already finished.
        writing.recv().unwrap();
        let (words, at) = counters.read_at(|| SAMPLE_TIME);
        assert_eq!((values(words), at), (PUBLISHED, SAMPLE_TIME));
        writer.join().unwrap();
    });
}
