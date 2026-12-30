//! The SNTP synchronization service: a task that starts when an interface has
//! an address, sets UTC from the configured servers through `sntpc`, and
//! resynchronizes periodically with a bounded exponential backoff on failure.
//! The delays are shorter until the first synchronization, because TLS needs
//! the network time.
//!
//! Kiss-of-death answers (RFC 5905 section 7.4) get a per-server policy:
//! `DENY` and `RSTR` ban the server until the next configuration change or
//! reboot, and `RATE` sets a monotonic `not_before` deadline for that server
//! (now plus the doubled interval): servers whose deadline has not passed are
//! skipped, and the service sleeps until the earliest deadline. Each event is
//! logged once per server. A successful answer resets the server's rate
//! multiplier.
//!
//! After the first network synchronization, a clock step larger than 1000 s is
//! applied only when a second answer confirms it: the signed offset (candidate
//! minus the current clock) of the two answers must agree within 5 s. The
//! servers are tried in order, so a confirming answer from another server or
//! resolved address is preferred; with a single server, a later exchange of
//! the same server confirms, which means a single-server setup only resists a
//! blind off-path attacker. A pending step expires only after twice the larger
//! of the resynchronization interval and the maximum retry delay (30 min), so
//! the confirming attempt always comes before the expiry.
//!
//! Query times carry a random jitter, as the NTP Pool vendor guidance asks:
//! 0 to 2 s before the first query, and 0 to 12 percent added to every
//! resynchronization interval, retry delay and deferred wait. Resolved server
//! names are cached for one hour, and dropped after a failed exchange.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::net::IpAddr;
use core::time::Duration;

use sntpc::{Error as SntpError, KissOfDeathCode};
use task::{Manager as TaskManager, TaskIdentifier};
use time::Timestamp;

use crate::{
    DnsQueryKind, Manager,
    sntp::{
        client::{self, Applied, Client, Failure, MAXIMUM_CLOCK_STEP, STEP_CONFIRMATION_TOLERANCE},
        configuration::{self, Configuration, MAXIMUM_RESYNC_INTERVAL},
    },
};
use io_error::Result;

/// How often to check that an interface has an address while waiting for the
/// network to come up.
pub(crate) const NETWORK_POLL_INTERVAL: Duration = Duration::from_secs(10);

/// The delay before the first retry after a failure.
pub(crate) const INITIAL_RETRY_DELAY: Duration = Duration::from_secs(60);

/// The largest delay between two attempts after failures.
pub(crate) const MAXIMUM_RETRY_DELAY: Duration = Duration::from_secs(1800);

/// After this many consecutive failures, and then again every
/// `FAILURE_LOG_STRIDE`-th failure, a warning is logged.
pub(crate) const REPEATED_FAILURE_LOG_THRESHOLD: u32 = 3;

/// The stride between two failure warnings once the threshold is reached.
pub(crate) const FAILURE_LOG_STRIDE: u32 = 10;

/// The largest multiplier a `RATE` kiss of death applies to one server's
/// resynchronization interval.
pub(crate) const MAXIMUM_RATE_MULTIPLIER: u32 = 64;

/// How long a resolved server name is reused before resolving it again.
pub(crate) const DNS_CACHE_LIFETIME: Duration = Duration::from_secs(3600);

/// Random delay before the first query, from zero up to this bound.
pub(crate) const FIRST_QUERY_JITTER: Duration = Duration::from_secs(2);

/// Random percentage added to every interval, retry delay and deferred wait,
/// from 0 up to this value.
pub(crate) const JITTER_PERCENT: u64 = 12;

/// The delay before retrying after `failures` consecutive failures: the
/// initial delay doubled per failure, capped at the maximum.
pub(crate) fn retry_delay(failures: u32) -> Duration {
    let shift = failures.saturating_sub(1).min(16);
    let factor = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
    let millis = (INITIAL_RETRY_DELAY.as_millis() as u64)
        .saturating_mul(factor)
        .min(MAXIMUM_RETRY_DELAY.as_millis() as u64);
    Duration::from_millis(millis)
}

/// The delay after a failed attempt: [`retry_delay`] if the service set the
/// clock before, or else 15 seconds, doubled per failure up to 5 minutes.
/// RFC 4330 does not permit a client to ask more often than each 15 seconds.
pub(crate) fn failure_delay(failures: u32, synchronized_once: bool) -> Duration {
    let delay = retry_delay(failures);
    if synchronized_once {
        delay
    } else {
        (delay / 4).min(Duration::from_secs(300))
    }
}

/// A random duration from zero up to `span`, from the network manager's random
/// device; zero when the device cannot be read.
fn jitter(network: &Manager, span: Duration) -> Duration {
    network.random_up_to(span)
}

/// `base` plus a random 0 to `JITTER_PERCENT` percent.
fn add_jitter(network: &Manager, base: Duration) -> Duration {
    let percent = network
        .random_u32()
        .map(|value| u64::from(value) % (JITTER_PERCENT + 1))
        .unwrap_or(0);
    let nanos = base.as_nanos().saturating_mul(u128::from(100 + percent)) / 100;
    Duration::from_nanos(nanos.min(u64::MAX as u128) as u64)
}

/// The per-server state the kiss-of-death policy keeps. It lives in memory
/// only: a reboot or a new configuration starts every server fresh.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ServerState {
    /// `DENY` or `RSTR`: the server is not queried again.
    banned: bool,
    /// How many times a `RATE` kiss of death doubled this server's interval.
    rate_multiplier: u32,
    /// Whether the kiss of death was already logged for this server.
    kiss_logged: bool,
    /// Monotonic instant before which a `RATE` kiss of death says the server
    /// must not be queried.
    not_before: Option<Duration>,
}

impl ServerState {
    /// The resynchronization interval of this server: the configured interval
    /// times the rate multiplier, saturated.
    fn interval(&self, base: Duration) -> Duration {
        base.checked_mul(self.rate_multiplier.max(1))
            .unwrap_or(MAXIMUM_RESYNC_INTERVAL)
    }

    /// Whether the server may not be queried at the monotonic instant `now`.
    fn blocked(&self, now: Duration) -> bool {
        self.banned || self.not_before.is_some_and(|deadline| now < deadline)
    }
}

/// The earliest monotonic deadline among the rate-limited servers that are not
/// yet due, if any.
fn earliest_deadline(states: &[ServerState], now: Duration) -> Option<Duration> {
    states
        .iter()
        .filter(|state| !state.banned)
        .filter_map(|state| state.not_before)
        .filter(|deadline| now < *deadline)
        .min()
}

/// Apply a kiss-of-death answer to one server's state and log it once. Returns
/// whether this call logged it. `now` is the monotonic instant and `base` the
/// configured resynchronization interval.
pub(crate) fn handle_kiss_of_death(
    state: &mut ServerState,
    code: KissOfDeathCode,
    server: &str,
    now: Duration,
    base: Duration,
) -> bool {
    match code {
        KissOfDeathCode::Deny | KissOfDeathCode::Rstr => {
            state.banned = true;
            if state.kiss_logged {
                return false;
            }
            state.kiss_logged = true;
            log::warning!(
                "SNTP: server {server} denied access ({}); not used again until the next configuration change or reboot",
                code.as_str()
            );
            true
        }
        KissOfDeathCode::Rate => {
            state.rate_multiplier = state
                .rate_multiplier
                .max(1)
                .saturating_mul(2)
                .min(MAXIMUM_RATE_MULTIPLIER);
            let interval = state.interval(base);
            state.not_before = Some(now.checked_add(interval).unwrap_or(Duration::MAX));
            if state.kiss_logged {
                return false;
            }
            state.kiss_logged = true;
            log::warning!(
                "SNTP: server {server} asked to slow down ({}); next query in {} s",
                code.as_str(),
                interval.as_secs()
            );
            true
        }
        _ => false,
    }
}

/// One successful synchronization.
#[derive(Clone, Debug)]
pub(crate) struct Outcome {
    /// The server that answered.
    pub server: &'static str,
    /// What applying the answer changed.
    pub applied: Applied,
    /// How long to wait before resynchronizing with this server.
    pub interval: Duration,
}

/// The result of one attempt over the configured servers.
#[derive(Clone, Debug)]
enum Attempt {
    Synchronized(Outcome),
    Failed(Failure),
    /// Every configured server denied access: nothing is queried until the
    /// next configuration change or reboot.
    AllBanned,
    /// Every usable server is rate-limited: wait until this monotonic deadline.
    Deferred(Duration),
    /// A clock step larger than the bound was seen but no second answer
    /// confirmed it yet.
    Unconfirmed,
}

/// A large clock step waiting for a confirming second answer: the signed
/// offset in nanoseconds (candidate minus the current clock), the server that
/// reported it, the address that answered, and the monotonic instant when it
/// was recorded. It expires after [`pending_step_age_limit`].
#[derive(Clone, Debug)]
struct PendingStep {
    offset_nanos: i128,
    server: usize,
    address: Option<IpAddr>,
    recorded_at: Duration,
}

/// The age limit of a pending step: the larger of the resynchronization
/// interval and the maximum retry delay, times two. After an unconfirmed step
/// the loop waits a retry delay (60 s first, doubling up to 30 min), so the
/// limit must exceed the longest wait before the confirming attempt: with the
/// smallest interval (60 s) a limit of one interval expired the step before
/// the next attempt and a single server could never confirm.
fn pending_step_age_limit(configuration: &Configuration) -> Duration {
    configuration
        .resync_interval
        .max(MAXIMUM_RETRY_DELAY)
        .saturating_mul(2)
}

/// Whether a pending step recorded at `recorded_at` is expired at `now`.
fn pending_step_expired(pending: &PendingStep, now: Duration, limit: Duration) -> bool {
    now.saturating_sub(pending.recorded_at) > limit
}

/// A cached name resolution.
struct DnsEntry {
    name: String,
    addresses: Vec<IpAddr>,
    resolved_at: Duration,
}

/// Resolve `name`, reusing the cached addresses while they are younger than
/// [`DNS_CACHE_LIFETIME`].
async fn resolve_cached(
    network: &Manager,
    cache: &mut Vec<DnsEntry>,
    name: &str,
    now: Duration,
) -> core::result::Result<Vec<IpAddr>, Failure> {
    if let Some(entry) = cache.iter().find(|entry| entry.name == name)
        && now.saturating_sub(entry.resolved_at) < DNS_CACHE_LIFETIME
    {
        return Ok(entry.addresses.clone());
    }
    let addresses = network
        .resolve(name, DnsQueryKind::A | DnsQueryKind::Aaaa, true, None)
        .await
        .map_err(|error| Failure::Io(error.kind()))?;
    match cache.iter_mut().find(|entry| entry.name == name) {
        Some(entry) => {
            entry.addresses = addresses.clone();
            entry.resolved_at = now;
        }
        None => cache.push(DnsEntry {
            name: String::from(name),
            addresses: addresses.clone(),
            resolved_at: now,
        }),
    }
    Ok(addresses)
}

/// Drop the cached resolution of `name`, for example after a failed exchange:
/// the next attempt resolves it again.
fn drop_cache_entry(cache: &mut Vec<DnsEntry>, name: &str) {
    cache.retain(|entry| entry.name != name);
}

/// The SNTP service, assembled from the runtime subsystems it needs.
pub struct Service {
    task_manager: &'static TaskManager,
    network: &'static Manager,
    time: &'static time::Manager<'static>,
    virtual_file_system: &'static virtual_file_system::VirtualFileSystem,
    minimum_timestamp: Timestamp,
}

impl Service {
    /// `minimum_timestamp` is the platform's floor for UTC, as Unix time in
    /// UTC: on a device without a battery clock, the build date, for example
    /// `time::Timestamp::from_seconds(BUILD_EPOCH as i64)`.
    /// Answers before it are rejected.
    pub fn new(
        task_manager: &'static TaskManager,
        network: &'static Manager,
        time: &'static time::Manager<'static>,
        virtual_file_system: &'static virtual_file_system::VirtualFileSystem,
        minimum_timestamp: Timestamp,
    ) -> Self {
        Self {
            task_manager,
            network,
            time,
            virtual_file_system,
            minimum_timestamp,
        }
    }

    /// Load the configuration and spawn the service task. The task runs until
    /// the system stops; its identifier is returned.
    pub async fn start(self, task: TaskIdentifier) -> Result<TaskIdentifier> {
        self.start_on(task, None).await
    }

    /// Start the service on a selected executor. With no selection, use the
    /// executor that calls this method.
    pub async fn start_on(
        self,
        task: TaskIdentifier,
        executor: Option<task::SpawnerIdentifier>,
    ) -> Result<TaskIdentifier> {
        // The configuration is allocated once, outside the task stack.
        let configuration: &'static Configuration = Box::leak(Box::new(
            configuration::load(self.virtual_file_system, task).await,
        ));
        let network = self.network;
        let time = self.time;
        let minimum_timestamp = self.minimum_timestamp;
        let service = move |_| async move {
            run(network, time, configuration, minimum_timestamp).await;
        };
        let name = "SNTP synchronization";
        match executor {
            Some(executor) => self
                .task_manager
                .spawn_on_executor(task, name, executor, service),
            None => self.task_manager.spawn(task, name, None, service).await,
        }
        .map(|(_, identifier)| identifier)
        .map_err(io_error::Kind::from)
    }
}

/// The service loop: wait for the network, synchronize, resynchronize after the
/// configured interval, and back off exponentially (bounded) on failure.
async fn run(
    network: &'static Manager,
    time: &'static time::Manager<'static>,
    configuration: &'static Configuration,
    minimum_timestamp: Timestamp,
) {
    let client = Client::new(network, time, Some(minimum_timestamp));
    let mut adapter: Option<client::SntpUdpSocket> = None;
    let mut states: Vec<ServerState> = configuration
        .servers
        .iter()
        .map(|_| ServerState::default())
        .collect();
    let mut dns_cache: Vec<DnsEntry> = Vec::new();
    let mut pending_step: Option<PendingStep> = None;
    let mut failures: u32 = 0;
    let mut synchronized_once = false;
    let mut first_query = true;

    loop {
        // Start when an interface has an address.
        while !network.has_ip_address(None).await {
            task::sleep(NETWORK_POLL_INTERVAL).await;
        }
        if first_query {
            first_query = false;
            task::sleep(jitter(network, FIRST_QUERY_JITTER)).await;
        }

        // The state of an attempt is large, and this task sleeps almost all of
        // the time. A separate heap block is free again after the attempt.
        match Box::pin(attempt(
            &client,
            network,
            time,
            configuration,
            &mut states,
            &mut adapter,
            &mut dns_cache,
            &mut pending_step,
        ))
        .await
        {
            Attempt::Synchronized(outcome) => {
                if !synchronized_once {
                    synchronized_once = true;
                    log_success(&outcome);
                }
                failures = 0;
                task::sleep(add_jitter(network, outcome.interval)).await;
            }
            Attempt::AllBanned => {
                // Nothing is queried until the next configuration change or
                // reboot; the kiss-of-death was already logged once.
                task::sleep(add_jitter(network, configuration.resync_interval)).await;
            }
            Attempt::Deferred(deadline) => {
                // Every usable server is rate-limited: wait for the earliest
                // deadline.
                let wait = deadline.saturating_sub(time.monotonic_now());
                task::sleep(add_jitter(network, wait)).await;
            }
            Attempt::Unconfirmed => {
                failures = failures.saturating_add(1);
                log::warning!(
                    "SNTP: a clock step larger than {} s is waiting for a confirming second answer",
                    MAXIMUM_CLOCK_STEP.as_secs()
                );
                task::sleep(add_jitter(network, retry_delay(failures))).await;
            }
            Attempt::Failed(error) => {
                failures = failures.saturating_add(1);
                if failures >= REPEATED_FAILURE_LOG_THRESHOLD
                    && (failures - REPEATED_FAILURE_LOG_THRESHOLD)
                        .is_multiple_of(FAILURE_LOG_STRIDE)
                {
                    log::warning!(
                        "SNTP: synchronization still failing after {failures} attempts (last error {error:?})"
                    );
                }
                let delay = failure_delay(failures, synchronized_once);
                task::sleep(add_jitter(network, delay)).await;
            }
        }
    }
}

/// Query the configured servers in order and apply the first valid answer.
/// Servers that are banned or rate-limited are skipped.
#[allow(clippy::too_many_arguments)]
async fn attempt(
    client: &Client<'_>,
    network: &Manager,
    time: &time::Manager<'_>,
    configuration: &'static Configuration,
    states: &mut [ServerState],
    adapter: &mut Option<client::SntpUdpSocket>,
    dns_cache: &mut Vec<DnsEntry>,
    pending_step: &mut Option<PendingStep>,
) -> Attempt {
    let now = time.monotonic_now();
    // A pending step expires after the age limit, which is always longer than
    // the wait before the confirming attempt.
    let age_limit = pending_step_age_limit(configuration);
    if let Some(pending) = pending_step.as_ref()
        && pending_step_expired(pending, now, age_limit)
    {
        *pending_step = None;
    }
    let mut last_error = Failure::Protocol(SntpError::Network);
    let mut queried = false;
    let mut unconfirmed = false;
    for (index, server) in configuration.servers.iter().enumerate() {
        if states[index].blocked(now) {
            continue;
        }
        queried = true;
        let addresses = match resolve_cached(network, dns_cache, server, now).await {
            Ok(addresses) => addresses,
            Err(error) => {
                last_error = error;
                continue;
            }
        };
        let result = match client.ensure_socket(adapter).await {
            Ok(socket) => client.exchange_addresses(&addresses, socket).await,
            Err(error) => Err(Failure::Io(error)),
        };
        match result {
            Ok(exchange) => {
                let candidate = match client.candidate(&exchange) {
                    Ok(candidate) => candidate,
                    Err(error) => {
                        last_error = error;
                        continue;
                    }
                };
                // After the first network synchronization, a step larger than
                // the bound is applied only when a second answer confirms it:
                // the signed offsets of the two answers must agree.
                let already_network = time
                    .status()
                    .synchronization()
                    .is_some_and(|status| status.source == time::ClockSource::Network);
                let offset_nanos = if already_network {
                    time.realtime_now()
                        .ok()
                        .map(|current| candidate.as_nanos() - current.as_nanos())
                } else {
                    None
                };
                match offset_nanos {
                    Some(offset_nanos)
                        if offset_nanos.abs() > MAXIMUM_CLOCK_STEP.as_nanos() as i128 =>
                    {
                        let confirmed = pending_step.as_ref().is_some_and(|pending| {
                            (offset_nanos - pending.offset_nanos).abs()
                                <= STEP_CONFIRMATION_TOLERANCE.as_nanos() as i128
                        });
                        if confirmed {
                            if let Some(pending) = pending_step.take()
                                && (pending.server != index
                                    || pending.address != Some(exchange.answered_from))
                            {
                                log::information!(
                                    "SNTP: the large clock step is confirmed by a second server or address"
                                );
                            }
                        } else {
                            *pending_step = Some(PendingStep {
                                offset_nanos,
                                server: index,
                                address: Some(exchange.answered_from),
                                recorded_at: now,
                            });
                            unconfirmed = true;
                            last_error = Failure::Protocol(SntpError::InvalidTimestamp);
                            continue;
                        }
                    }
                    // Any other answer (in range, or before the first network
                    // synchronization) clears the pending step, so a stale
                    // step can never confirm a later answer.
                    _ => *pending_step = None,
                }
                match client.apply(&exchange) {
                    Ok(applied) => {
                        // A success clears the rate multiplier of the server
                        // that answered.
                        states[index].rate_multiplier = 1;
                        return Attempt::Synchronized(Outcome {
                            server: &configuration.servers[index],
                            applied,
                            interval: states[index].interval(configuration.resync_interval),
                        });
                    }
                    Err(error) => last_error = error,
                }
            }
            Err(Failure::Protocol(SntpError::KissOfDeath(code))) => {
                handle_kiss_of_death(
                    &mut states[index],
                    code,
                    server,
                    time.monotonic_now(),
                    configuration.resync_interval,
                );
                last_error = Failure::Protocol(SntpError::KissOfDeath(code));
            }
            Err(error) => {
                // A failed or timed-out exchange: resolve the name again on
                // the next attempt.
                drop_cache_entry(dns_cache, server);
                last_error = error;
            }
        }
    }
    if unconfirmed {
        Attempt::Unconfirmed
    } else if queried {
        if client::invalidates_socket(last_error) {
            // The interface may have changed: rebuild the socket.
            *adapter = None;
        }
        Attempt::Failed(last_error)
    } else if let Some(deadline) = earliest_deadline(states, now) {
        Attempt::Deferred(deadline)
    } else {
        Attempt::AllBanned
    }
}

// The offset is an integer: a floating-point number in one message links about
// 10 KB of conversion code on a 32-bit target.
fn log_success(outcome: &Outcome) {
    log::information!(
        "SNTP: UTC synchronized from {} (offset {:+} us, round trip {} ms, accuracy {} ms)",
        outcome.server,
        outcome.applied.server_offset_micros,
        outcome.applied.round_trip.as_millis(),
        outcome.applied.accuracy.as_millis()
    );
}

#[cfg(test)]
mod tests;
