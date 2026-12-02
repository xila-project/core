use loom::{
    model,
    sync::{Arc, Mutex},
    thread,
};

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
