use loom::{
    model,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering, fence},
    },
    thread,
};

const BUSY: usize = 0;
const IDLE: usize = 2;
const PERIOD_START: usize = 4;
const WORDS: usize = 6;

// Model metrics.rs's Words protocol. The clock callback stays between the
// reader fences and after the writer fence, as in read_at and write_at.
struct SequenceLock {
    sequence: AtomicU32,
    words: [AtomicU32; WORDS],
}

impl SequenceLock {
    fn new() -> Self {
        Self {
            sequence: AtomicU32::new(0),
            words: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    fn write(&self, start_fence: Ordering, clock: impl FnOnce() -> u64, busy: u64, idle: u64) {
        let sequence = self.sequence.load(Ordering::Relaxed);
        self.sequence
            .store(sequence.wrapping_add(1), Ordering::Relaxed);
        fence(start_fence);
        let at = clock();
        for (index, value) in [(BUSY, busy), (IDLE, idle), (PERIOD_START, at)] {
            self.words[index].store(value as u32, Ordering::Relaxed);
            self.words[index + 1].store((value >> 32) as u32, Ordering::Relaxed);
        }
        self.sequence
            .store(sequence.wrapping_add(2), Ordering::Release);
    }

    fn read(&self, mut clock: impl FnMut() -> u64) -> ([u64; 3], u64) {
        loop {
            let before = self.sequence.load(Ordering::Acquire);
            if before & 1 == 0 {
                let words: [u32; WORDS] =
                    std::array::from_fn(|index| self.words[index].load(Ordering::Relaxed));
                fence(Ordering::SeqCst);
                let at = clock();
                fence(Ordering::SeqCst);
                if self.sequence.load(Ordering::Relaxed) == before {
                    let values = [BUSY, IDLE, PERIOD_START]
                        .map(|index| u64::from(words[index]) | (u64::from(words[index + 1]) << 32));
                    return (values, at);
                }
            }
            // Let the writer run when the reader would otherwise spin.
            thread::yield_now();
        }
    }
}

fn check_sequence_lock(start_fence: Ordering) {
    // All six words change between snapshots. A mixed pair or a mixed
    // snapshot must differ from both complete snapshots.
    const PUBLISHED: [u64; 3] = [0x1_0000_0002, 0x3_0000_0004, 0x5_0000_0006];
    const SAMPLE_TIME: u64 = 0x7_0000_0008;

    model(move || {
        let counters = Arc::new(SequenceLock::new());
        let writer_counters = counters.clone();
        let writer = thread::spawn(move || {
            writer_counters.write(start_fence, || PUBLISHED[2], PUBLISHED[0], PUBLISHED[1]);
        });

        let (values, at) = counters.read(|| SAMPLE_TIME);
        assert!(
            values == [0; 3] || values == PUBLISHED,
            "torn sample {values:x?}"
        );
        assert_eq!(at, SAMPLE_TIME);

        writer.join().unwrap();
        assert_eq!(counters.read(|| SAMPLE_TIME), (PUBLISHED, SAMPLE_TIME));
    });
}

#[test]
fn executor_sequence_lock_preserves_every_word() {
    check_sequence_lock(Ordering::SeqCst);
}

#[test]
fn task_sequence_lock_preserves_every_word() {
    // Words::write uses a release fence and no clock. The supplied constant
    // clocks add no shared memory operations.
    check_sequence_lock(Ordering::Release);
}

#[test]
fn reader_retries_an_in_progress_write() {
    model(|| {
        let counters = Arc::new(SequenceLock::new());
        let (started, writing) = loom::sync::mpsc::channel();
        let writer_counters = counters.clone();
        let writer = thread::spawn(move || {
            writer_counters.write(
                Ordering::SeqCst,
                || {
                    started.send(()).unwrap();
                    7
                },
                3,
                5,
            );
        });
        // The odd sequence is visible. The reader must wait for the writer
        // or see the complete update if the writer already finished.
        writing.recv().unwrap();
        assert_eq!(counters.read(|| 11), ([3, 5, 7], 11));
        writer.join().unwrap();
    });
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sample {
    busy: u64,
    idle: u64,
    timestamp: u64,
}

impl Sample {
    fn assert_at_least(self, previous: Self) {
        assert!(self.busy >= previous.busy);
        assert!(self.idle >= previous.idle);
        assert!(self.timestamp >= previous.timestamp);
    }

    fn maximum(self, previous: Self) -> Self {
        Self {
            busy: self.busy.max(previous.busy),
            idle: self.idle.max(previous.idle),
            timestamp: self.timestamp.max(previous.timestamp),
        }
    }
}

fn clamp(high_water: &Mutex<Sample>, raw: Sample) -> Sample {
    // Model ExecutorCounters::sample_at's single critical section.
    let mut high_water = high_water.lock().unwrap();
    let reported = raw.maximum(*high_water);
    *high_water = reported;
    reported
}

#[test]
fn readers_keep_the_high_water_mark_after_extrapolation() {
    model(|| {
        let high_water = Arc::new(Mutex::new(Sample::default()));
        let other_high_water = high_water.clone();

        // Both readers can take a raw sample before a period ends. A later
        // sample can contain a lower clock or a lower total once it ends.
        let busy = Sample {
            busy: 60,
            idle: 20,
            timestamp: 150,
        };
        let idle = Sample {
            busy: 50,
            idle: 40,
            timestamp: 145,
        };
        let finished = Sample {
            busy: 55,
            idle: 35,
            timestamp: 140,
        };

        let other = thread::spawn(move || {
            let first = clamp(&other_high_water, busy);
            let second = clamp(&other_high_water, finished);
            second.assert_at_least(first);
            second
        });
        let first = clamp(&high_water, idle);
        let second = clamp(&high_water, finished);
        second.assert_at_least(first);
        let other = other.join().unwrap();

        let final_sample = clamp(&high_water, finished);
        assert_eq!(
            final_sample,
            Sample {
                busy: 60,
                idle: 40,
                timestamp: 150
            }
        );
        final_sample.assert_at_least(second);
        final_sample.assert_at_least(other);
    });
}
