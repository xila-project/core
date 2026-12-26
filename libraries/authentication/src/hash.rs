//! Password derivation and salt generation.

use alloc::{
    format,
    string::{String, ToString},
};
use base16ct::lower;
use pbkdf2::pbkdf2_hmac;
use sha2::Sha256;
use shared::slice::wipe_bytes;
use subtle::ConstantTimeEq;
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

use crate::{Error, RANDOM_DEVICE_PATH, Result};

const ALGORITHM: &str = "pbkdf2-sha256";
// Core #1164 measured 10,855 Thumb instructions per iteration. At
// 1.5 cycles per instruction and 64 MHz, 2,000 rounds take about 0.51 seconds.
const ITERATIONS: u16 = 2_000;
const MAX_ITERATIONS: u16 = 8_192;
const DERIVED_LENGTH: usize = 32;
pub(crate) const SALT_LENGTH: usize = 16;

pub(crate) async fn generate_salt(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> Result<String> {
    let mut random = [0; SALT_LENGTH];
    File::read_slice_from_path(virtual_file_system, task, RANDOM_DEVICE_PATH, &mut random)
        .await
        .map_err(Error::FailedToReadRandomDevice)?;

    Ok(encode_salt(&random))
}

/// Text of a salt in an account record.
pub(crate) fn encode_salt(random: &[u8; SALT_LENGTH]) -> String {
    let mut encoded = [0; SALT_LENGTH * 2];
    lower::encode_str(random, &mut encoded).unwrap().to_string()
}

pub(crate) fn hash_password(password: &str, salt: &str) -> String {
    let mut derived = [0; DERIVED_LENGTH];
    let mut encoded = [0; DERIVED_LENGTH * 2];
    derive(password, salt, ITERATIONS, &mut derived);
    let digest = lower::encode_str(&derived, &mut encoded).unwrap();
    let hash = format!("{ALGORITHM}${ITERATIONS}${digest}");
    wipe_bytes(&mut derived);
    wipe_bytes(&mut encoded);
    hash
}

pub(crate) fn password_matches(password: &str, salt: &str, stored: &str) -> bool {
    let Some((algorithm, parameters)) = stored.split_once('$') else {
        return false;
    };
    if algorithm != ALGORITHM || salt.len() != 32 {
        return false;
    }
    let Some((iterations, digest)) = parameters.split_once('$') else {
        return false;
    };
    // Accept only the canonical decimal form, so that one record has one text.
    if iterations.starts_with('0') || !iterations.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    // Set a minimum work factor and bound the time spent in the executor.
    let Ok(iterations) = iterations.parse::<u16>() else {
        return false;
    };
    let mut expected = [0; DERIVED_LENGTH];
    if !(ITERATIONS..=MAX_ITERATIONS).contains(&iterations)
        || digest.len() != DERIVED_LENGTH * 2
        || lower::decode(digest, &mut expected).is_err()
    {
        return false;
    }

    let mut derived = [0; DERIVED_LENGTH];
    derive(password, salt, iterations, &mut derived);
    let matches = bool::from(derived.ct_eq(&expected));
    wipe_bytes(&mut derived);
    matches
}

fn derive(password: &str, salt: &str, iterations: u16, output: &mut [u8; DERIVED_LENGTH]) {
    // Use the same SHA-256 type as the hash device. The generic digest avoids
    // opening a device file for each HMAC and can use a hardware digest later.
    pbkdf2_hmac::<Sha256>(
        password.as_bytes(),
        salt.as_bytes(),
        u32::from(iterations),
        output,
    );
}

#[cfg(test)]
mod tests {
    use super::password_matches;

    const SALT: &str = "000102030405060708090a0b0c0d0e0f";
    const DIGEST: &str = "8581bbf3f642a6179929aae2c8cd8c9e9b6c63748356aa4465fd8b29f8821030";

    #[test]
    fn verifies_a_pbkdf2_sha256_password() {
        let stored = alloc::format!("pbkdf2-sha256$2000${DIGEST}");
        assert!(password_matches("password", SALT, &stored));
        assert!(!password_matches("wrong password", SALT, &stored));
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
