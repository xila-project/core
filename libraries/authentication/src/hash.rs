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
// Core #1164 measured about 10,900 Thumb instructions per iteration. At
// 1.5 cycles per instruction and 64 MHz, 2,000 rounds take about 0.5 s.
const ITERATIONS: u16 = 2_000;
const MAX_ITERATIONS: u16 = 8_192;
const DERIVED_LENGTH: usize = 32;

pub(crate) async fn generate_salt(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> Result<String> {
    let mut random = [0; 16];
    File::read_slice_from_path(virtual_file_system, task, RANDOM_DEVICE_PATH, &mut random)
        .await
        .map_err(Error::FailedToReadRandomDevice)?;

    let mut encoded = [0; 32];
    Ok(lower::encode_str(&random, &mut encoded)
        .unwrap()
        .to_string())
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
    // Bound the time spent in the executor even if the record is corrupt.
    let Ok(iterations) = iterations.parse::<u16>() else {
        return false;
    };
    let mut expected = [0; DERIVED_LENGTH];
    if !(1..=MAX_ITERATIONS).contains(&iterations)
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

    #[test]
    fn verification_uses_the_stored_algorithm_and_iteration_count() {
        let salt = "000102030405060708090a0b0c0d0e0f";
        let digest = "895635b48f2a078a50def99bba3d8b10de8dc786c7d84326e86296f6b57121a0";
        let stored = alloc::format!("pbkdf2-sha256$2${digest}");

        assert!(password_matches("password", salt, &stored));
        assert!(!password_matches("wrong password", salt, &stored));
        for parameters in ["pbkdf2-sha512$2", "pbkdf2-sha256$0", "pbkdf2-sha256$8193"] {
            let stored = alloc::format!("{parameters}${digest}");
            assert!(!password_matches("password", salt, &stored));
        }
    }
}
