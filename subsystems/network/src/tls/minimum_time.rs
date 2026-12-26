//! The lower limit of UTC, from the certificates that this device verified.
//!
//! A certificate authority signs the start of the validity period
//! (`notBefore`) of a certificate. After a complete verification, this value
//! proves that UTC is not before it. The unauthenticated network time is never
//! stored: one false answer from the future would then stop TLS after each
//! restart (decision record 0448).

use alloc::{boxed::Box, string::ToString};

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use virtual_file_system::VirtualFileSystem;

use super::Clock;
use crate::configuration_file::{read_text, replace_text};

pub(super) const PATH: &str = "/system/trust/minimum_time";

/// The decimal digits of the largest `u64`.
const MAXIMUM_SIZE: usize = 20;

/// The smallest increase that is stored. An application can select the servers,
/// so this step limits the number of writes to one for each day of real time.
const STEP: u64 = 24 * 60 * 60;

const ROOT_TASK: task::TaskIdentifier = task::Manager::ROOT_TASK_IDENTIFIER;

/// The stored limit in Unix seconds, or `None` before the first connection.
pub(super) struct MinimumTime(Mutex<CriticalSectionRawMutex, Option<u64>>);

impl MinimumTime {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Give the stored limit to `clock` before the first connection. Without a
    /// usable file, the build date of the firmware stays the limit.
    pub(super) async fn load(&self, file_system: &VirtualFileSystem, clock: &Clock<'_>) {
        let mut limit = self.0.lock().await;
        if limit.is_some() {
            return;
        }
        // The state of the read is on the heap only during the read. It does not
        // make the future of each connection larger. The same applies to `store`.
        let stored = Box::pin(read_text(file_system, ROOT_TASK, PATH, MAXIMUM_SIZE))
            .await
            .and_then(|text| {
                text.map_or(Ok(0), |text| {
                    text.parse().map_err(|_| io_error::Kind::InvalidData)
                })
            })
            .unwrap_or_else(|error| {
                log::warning!("TLS: {PATH} is not used: {error}");
                0
            });
        clock.raise(stored);
        *limit = Some(stored.max(clock.minimum_unix_time));
    }

    /// Store the start of the validity period of a verified certificate if it
    /// is at least one step after the limit. A failure does not stop the
    /// connection. The limit in memory changes first, so a failed or cancelled
    /// write is not repeated for the same step before the next start.
    pub(super) async fn store(&self, file_system: &VirtualFileSystem, not_before: u64) {
        let mut limit = self.0.lock().await;
        if not_before < limit.unwrap_or(0).saturating_add(STEP) {
            return;
        }
        *limit = Some(not_before);
        let text = not_before.to_string();
        if let Err(error) = Box::pin(replace_text(file_system, ROOT_TASK, PATH, &text)).await {
            log::warning!("TLS: cannot store {PATH}: {error}");
        }
    }
}
