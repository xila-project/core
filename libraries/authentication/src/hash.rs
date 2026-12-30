//! Password derivation and salt generation.

use alloc::{
    format,
    string::{String, ToString},
};
use base16ct::lower;
use core::hint::black_box;
use pbkdf2::hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use shared::future::{SingleCopy, single_copy};
use subtle::ConstantTimeEq;
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};
use zeroize::Zeroize;

use crate::{RANDOM_DEVICE_PATH, Result};

const ALGORITHM: &str = "pbkdf2-sha256";
// Core #1164 measured 10,855 Thumb instructions per iteration. At
// 1.5 cycles per instruction and 64 MHz, 2,000 rounds take about 0.51 seconds.
const ITERATIONS: u16 = 2_000;
const MAX_ITERATIONS: u16 = 8_192;
const DERIVED_LENGTH: usize = 32;
pub(crate) const SALT_LENGTH: usize = 16;
/// Rounds between two yields. With the figures above, they take about 4 ms at
/// 240 MHz and 16 ms at 64 MHz.
const ITERATIONS_PER_POLL: u16 = 64;

/// Bytes of a derivation. The drop erases them, also when the future that holds
/// them is dropped between two polls.
struct Secret([u8; DERIVED_LENGTH]);

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
        #[cfg(test)]
        tests::ERASED.with(|erased| erased.set(erased.get() + u8::from(self.0 == [0; _])));
    }
}

/// The two values of an account record that depend on its password.
pub(crate) struct NewPassword {
    pub(crate) salt: String,
    pub(crate) hash: String,
}

/// Hashes `password` with a random salt.
#[inline(never)]
pub(crate) fn hash_new_password(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    password: &str,
) -> SingleCopy<impl Future<Output = Result<NewPassword>>> {
    single_copy(async move {
        let mut random = [0; SALT_LENGTH];
        File::read_slice_from_path(virtual_file_system, task, RANDOM_DEVICE_PATH, &mut random)
            .await?;
        let salt = encode_salt(&random);
        let hash = hash_password(password, &salt).await;
        Ok(NewPassword { salt, hash })
    })
}

/// Text of a salt in an account record.
pub(crate) fn encode_salt(random: &[u8; SALT_LENGTH]) -> String {
    let mut encoded = [0; SALT_LENGTH * 2];
    lower::encode_str(random, &mut encoded).unwrap().to_string()
}

pub(crate) async fn hash_password(password: &str, salt: &str) -> String {
    let derived = derive(password, salt.as_bytes(), ITERATIONS).await;
    let mut encoded = [0; DERIVED_LENGTH * 2];
    let digest = lower::encode_str(&derived.0, &mut encoded).unwrap();
    let hash = format!("{ALGORITHM}${ITERATIONS}${digest}");
    encoded.zeroize();
    hash
}

pub(crate) async fn password_matches(password: &str, salt: &str, stored: &str) -> bool {
    // Each refusal takes the same path, also for a damaged record.
    // `MAXIMUM_ACCOUNT_RECORD_SIZE` limits the length of a damaged salt.
    let (is_valid, iterations, expected) = match parse_record(salt, stored) {
        Some((iterations, expected)) => (true, iterations, expected),
        None => (false, ITERATIONS, [0; DERIVED_LENGTH]),
    };
    let derived = derive(password, salt.as_bytes(), iterations).await;
    bool::from(derived.0.ct_eq(&expected)) && is_valid
}

/// The rounds and the derived bytes of a valid record.
fn parse_record(salt: &str, stored: &str) -> Option<(u16, [u8; DERIVED_LENGTH])> {
    let (algorithm, parameters) = stored.split_once('$')?;
    let (iterations, digest) = parameters.split_once('$')?;
    // Accept only the canonical decimal form, so that one record has one text.
    if algorithm != ALGORITHM
        || salt.len() != SALT_LENGTH * 2
        || iterations.starts_with('0')
        || !iterations.bytes().all(|byte| byte.is_ascii_digit())
        || digest.len() != DERIVED_LENGTH * 2
    {
        return None;
    }
    let iterations = iterations.parse().ok()?;
    let mut expected = [0; DERIVED_LENGTH];
    lower::decode(digest, &mut expected).ok()?;
    // Set a minimum work factor and bound the processor time.
    (ITERATIONS..=MAX_ITERATIONS)
        .contains(&iterations)
        .then_some((iterations, expected))
}

/// Does the work of the check of a wrong password, without an account record.
///
/// A caller that refuses without a call of [`crate::user::authenticate_user`]
/// can call this function, so that each refusal takes the same path.
/// `authenticate_user` does no derivation for an empty password.
#[inline(never)]
pub fn derive_for_nothing(password: &str) -> SingleCopy<impl Future<Output = ()>> {
    single_copy(async move {
        // Nobody keeps the result, so the salt needs no random bytes.
        black_box(&derive(password, password.as_bytes(), ITERATIONS).await.0);
    })
}

/// Derives one PBKDF2 output block (RFC 8018, section 5.2) and yields after each
/// [`ITERATIONS_PER_POLL`] rounds. The `pbkdf2` crate has no function that stops
/// between two rounds.
///
/// The caller must not hold a lock that another task takes with
/// `task::block_on`, for example the graphics lock.
#[inline(never)]
fn derive(
    password: &str,
    salt: &[u8],
    iterations: u16,
) -> SingleCopy<impl Future<Output = Secret>> {
    single_copy(derive_body(password, salt, iterations))
}

async fn derive_body(password: &str, salt: &[u8], iterations: u16) -> Secret {
    // Use the same SHA-256 type as the hash device. The generic digest avoids
    // opening a device file for each HMAC and can use a hardware digest later.
    // The `zeroize` feature of `sha2` erases the key state when it is dropped.
    let key = Hmac::<Sha256>::new_from_slice(password.as_bytes())
        .expect("HMAC accepts a key of any length");
    let mut round = Secret(authenticate(&key, &[salt, &1_u32.to_be_bytes()]));
    let mut derived = Secret(round.0);
    for iteration in 1..iterations {
        if iteration % ITERATIONS_PER_POLL == 0 {
            task::yield_now().await;
        }
        round.0 = authenticate(&key, &[&round.0]);
        for (derived, round) in derived.0.iter_mut().zip(&round.0) {
            *derived ^= round;
        }
    }
    // With this copy, `derived` erases itself on drop.
    Secret(derived.0)
}

/// HMAC of `parts`. The first round and the others share this function, so that
/// flash memory holds one copy of it.
fn authenticate(key: &Hmac<Sha256>, parts: &[&[u8]]) -> [u8; DERIVED_LENGTH] {
    #[cfg(test)]
    tests::ROUNDS.with(|rounds| rounds.set(rounds.get() + 1));
    let mut state = key.clone();
    for part in parts {
        state.update(part);
    }
    state.finalize().into_bytes().into()
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::{DERIVED_LENGTH, ITERATIONS, ITERATIONS_PER_POLL, SALT_LENGTH};
    use alloc::{boxed::Box, format, string::String};
    use core::{
        cell::Cell,
        pin::pin,
        task::{Context, Poll, Waker},
    };
    use std::{sync::Mutex, time::Instant};

    std::thread_local! {
        /// Rounds of the derivations of this thread.
        pub(super) static ROUNDS: Cell<u16> = const { Cell::new(0) };
        /// Values of [`super::Secret`] that this thread erased.
        pub(super) static ERASED: Cell<u8> = const { Cell::new(0) };
    }

    /// Longer than a block of SHA-256: HMAC hashes such a password first.
    fn long_text() -> String {
        let text = format!("{:?}", Instant::now()).repeat(3);
        assert!(text.len() > 64);
        text
    }

    /// The rounds and the yields of `derivation`.
    fn work(derivation: impl Future) -> (u16, u16) {
        ROUNDS.set(0);
        let mut derivation = pin!(derivation);
        let mut context = Context::from_waker(Waker::noop());
        let mut yields = 0;
        while derivation.as_mut().poll(&mut context).is_pending() {
            yields += 1;
        }
        (ROUNDS.get(), yields)
    }

    #[test]
    fn a_derivation_for_nothing_has_the_work_of_a_check() {
        let long = long_text();
        let salt = &long[..SALT_LENGTH * 2];
        for password in [&long[..8], &long] {
            // A record of another password.
            let stored = task::block_on(super::hash_password(&long[1..], salt));
            let check = work(super::password_matches(password, salt, &stored));
            assert_eq!(check, (ITERATIONS, (ITERATIONS - 1) / ITERATIONS_PER_POLL));
            assert_eq!(work(super::derive_for_nothing(password)), check);
            // A damaged hash and damaged salts.
            for (salt, stored) in [(salt, &long), (&salt[1..], &stored), (&long, &stored)] {
                let refusal = work(super::password_matches(password, salt, stored));
                assert_eq!(refusal, check);
            }
        }
    }

    #[test]
    fn a_derivation_in_parts_computes_pbkdf2() {
        let password = long_text();
        let salt = &password.as_bytes()[..32];
        for iterations in [1, ITERATIONS_PER_POLL, ITERATIONS_PER_POLL + 1, ITERATIONS] {
            assert_eq!(
                task::block_on(super::derive(&password, salt, iterations)).0,
                pbkdf2(&password, salt, iterations),
                "{iterations}"
            );
        }
    }

    fn pbkdf2(password: &str, salt: &[u8], iterations: u16) -> [u8; DERIVED_LENGTH] {
        let mut expected = [0; DERIVED_LENGTH];
        let password = password.as_bytes();
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password, salt, iterations.into(), &mut expected);
        expected
    }

    #[test]
    fn a_derivation_erases_itself_on_drop() {
        let password = long_text();
        let salt = &password.as_bytes()[..32];
        let mut context = Context::from_waker(Waker::noop());
        let start = || {
            ERASED.set(0);
            // One yield before the end.
            Box::pin(super::derive(&password, salt, ITERATIONS_PER_POLL + 1))
        };

        let mut derivation = start();
        assert!(derivation.as_mut().poll(&mut context).is_pending());
        assert_eq!(ERASED.get(), 0);
        drop(derivation);
        // The last round and the sum of the rounds.
        assert_eq!(ERASED.get(), 2);

        let mut derivation = start();
        let result = loop {
            if let Poll::Ready(result) = derivation.as_mut().poll(&mut context) {
                break result;
            }
        };
        // The finished derivation keeps no value, and the caller has the result.
        assert_eq!(ERASED.get(), 2);
        drop(result);
        assert_eq!(ERASED.get(), 3);
    }

    fn password_matches(password: &str, salt: &str, stored: &str) -> bool {
        task::block_on(super::password_matches(password, salt, stored))
    }

    const SALT: &str = "000102030405060708090a0b0c0d0e0f";
    const DIGEST: &str = "8581bbf3f642a6179929aae2c8cd8c9e9b6c63748356aa4465fd8b29f8821030";

    #[test]
    fn verifies_a_pbkdf2_sha256_password() {
        let stored = alloc::format!("pbkdf2-sha256$2000${DIGEST}");
        assert!(password_matches("password", SALT, &stored));
        assert!(!password_matches("wrong password", SALT, &stored));
    }

    #[task::test]
    async fn another_task_runs_during_the_derivation() {
        static RUNS: Mutex<u16> = Mutex::new(0);
        static FINISHED: Mutex<bool> = Mutex::new(false);
        let task_manager = task::test_manager();
        let task = task_manager.get_current_task_identifier().await;
        let (peer, _) = task_manager
            .spawn(task, "peer", None, async move |_| {
                while !*FINISHED.lock().unwrap() {
                    *RUNS.lock().unwrap() += 1;
                    task::yield_now().await;
                }
            })
            .await
            .unwrap();

        // A wrong password needs the complete derivation too.
        let password = "password".repeat(2);
        let stored = alloc::format!("pbkdf2-sha256$2000${DIGEST}");
        assert!(!super::password_matches(&password, SALT, &stored).await);

        let runs = *RUNS.lock().unwrap();
        *FINISHED.lock().unwrap() = true;
        peer.join().await;
        // The peer runs one time for each yield. The first one can be too early.
        assert!(runs >= ITERATIONS / ITERATIONS_PER_POLL - 1, "{runs}");
    }

    #[test]
    fn rejects_a_valid_digest_below_the_minimum_work_factor() {
        let stored = concat!(
            "pbkdf2-sha256$2$",
            "895635b48f2a078a50def99bba3d8b10de8dc786c7d84326e86296f6b57121a0",
        );
        assert!(!password_matches("password", SALT, stored));
    }

    #[test]
    fn rejects_malformed_password_records() {
        for header in [
            "pbkdf2-sha512$2000",
            "pbkdf2-sha256$0",
            "pbkdf2-sha256$1999",
            "pbkdf2-sha256$+2000",
            "pbkdf2-sha256$02000",
            "pbkdf2-sha256$",
            "pbkdf2-sha256$8193",
            "pbkdf2-sha256$65536",
            "pbkdf2-sha256$100000",
        ] {
            let stored = alloc::format!("{header}${DIGEST}");
            assert!(!password_matches("password", SALT, &stored), "{header}");
        }
        let stored = alloc::format!("pbkdf2-sha256$2000${DIGEST}");
        assert!(!password_matches("password", &SALT[..31], &stored));
        for stored in [
            DIGEST,
            "pbkdf2-sha256$2000",
            &alloc::format!("pbkdf2-sha256$2000${}", &DIGEST[..62]),
            &alloc::format!("pbkdf2-sha256$2000${}z", &DIGEST[..63]),
        ] {
            assert!(!password_matches("password", SALT, stored), "{stored}");
        }
    }
}
