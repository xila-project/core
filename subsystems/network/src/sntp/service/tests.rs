use core::assert_matches;

use super::*;
use crate::sntp::support::{TEST_MUTEX, host_time_manager, spawn_scripted_server, valid_answer};
use crate::tests::initialize;
use alloc::vec;
use core::cell::Cell;
use time::{ClockSource, RealtimeSample};

/// 2027-01-01 00:00:00 UTC, in Unix nanoseconds.
const T0: i128 = 1_800_000_000_000_000_000;

/// A static configuration with the given server names and a one-hour
/// resynchronization interval.
fn test_configuration(servers: &[&str]) -> &'static Configuration {
    Box::leak(Box::new(Configuration {
        servers: servers.iter().map(|name| String::from(*name)).collect(),
        resync_interval: Duration::from_secs(3600),
    }))
}

/// Set the clock to `nanos`, claiming a network synchronization.
fn set_network_clock(time: &time::Manager<'_>, nanos: i128) {
    time.set_realtime(RealtimeSample {
        timestamp: Timestamp::new(
            i64::try_from(nanos.div_euclid(1_000_000_000)).unwrap(),
            nanos.rem_euclid(1_000_000_000) as u32,
        )
        .unwrap(),
        source: ClockSource::Network,
        resolution: Duration::from_secs(1),
        accuracy: None,
    })
    .unwrap();
}

#[test]
fn retry_delay_doubles_and_is_bounded() {
    // (consecutive failures, delay in seconds, delay before the first network time)
    for (failures, seconds, first_time_seconds) in [
        (1, 60, 15),
        (2, 120, 30),
        (5, 960, 240),
        (6, 1800, 300),
        (u32::MAX, 1800, 300),
    ] {
        let delays = [true, false].map(|once| failure_delay(failures, once));
        let expected = [seconds, first_time_seconds].map(Duration::from_secs);
        assert_eq!(delays, expected, "{failures} failures");
    }
}

#[test]
fn failure_logging_points() {
    let logged: Vec<u32> = (1..=25u32)
        .filter(|failures| {
            *failures >= REPEATED_FAILURE_LOG_THRESHOLD
                && (failures - REPEATED_FAILURE_LOG_THRESHOLD).is_multiple_of(FAILURE_LOG_STRIDE)
        })
        .collect();
    assert_eq!(logged, vec![3, 13, 23]);
}

#[test]
fn deny_and_rstr_ban_the_server_and_log_once() {
    let base = Duration::from_secs(3600);
    for code in [KissOfDeathCode::Deny, KissOfDeathCode::Rstr] {
        let mut state = ServerState::default();
        assert!(handle_kiss_of_death(
            &mut state,
            code,
            "a",
            Duration::ZERO,
            base
        ));
        assert!(state.banned);
        assert_eq!(state.interval(base), base);
        assert!(state.blocked(Duration::ZERO));
        assert!(!handle_kiss_of_death(
            &mut state,
            code,
            "a",
            Duration::ZERO,
            base
        ));
    }
}

#[test]
fn rate_sets_a_monotonic_deadline_and_doubles_the_interval_bounded() {
    let base = Duration::from_secs(3600);
    let now = Duration::from_secs(1000);
    let mut state = ServerState::default();
    assert!(handle_kiss_of_death(
        &mut state,
        KissOfDeathCode::Rate,
        "a",
        now,
        base
    ));
    // The next query is not before now plus the doubled interval.
    assert_eq!(state.not_before, Some(now + base * 2));
    assert_eq!(state.interval(base), base * 2);
    assert!(state.blocked(now + base * 2 - Duration::from_secs(1)));
    assert!(!state.blocked(now + base * 2));
    // A second RATE moves the deadline again but is not logged again.
    assert!(!handle_kiss_of_death(
        &mut state,
        KissOfDeathCode::Rate,
        "a",
        now,
        base
    ));
    assert_eq!(state.not_before, Some(now + base * 4));
    assert_eq!(state.interval(base), base * 4);
    for _ in 0..10 {
        handle_kiss_of_death(&mut state, KissOfDeathCode::Rate, "a", now, base);
    }
    assert_eq!(state.interval(base), base * MAXIMUM_RATE_MULTIPLIER);
    assert_eq!(state.not_before, Some(now + base * MAXIMUM_RATE_MULTIPLIER));
    assert!(!state.banned);
}

#[test]
fn with_two_servers_only_the_rate_limited_one_is_skipped() {
    let base = Duration::from_secs(3600);
    let now = Duration::from_secs(1000);
    let mut states = vec![ServerState::default(), ServerState::default()];
    assert!(handle_kiss_of_death(
        &mut states[0],
        KissOfDeathCode::Rate,
        "a",
        now,
        base
    ));
    assert!(states[0].blocked(now), "server 0 waits for its deadline");
    assert!(!states[1].blocked(now), "server 1 is still queried");
    assert_eq!(earliest_deadline(&states, now), Some(now + base * 2));
    // Once both are limited, the earliest deadline wins.
    let later = now + base * 2;
    assert!(handle_kiss_of_death(
        &mut states[1],
        KissOfDeathCode::Rate,
        "b",
        later,
        base
    ));
    assert_eq!(earliest_deadline(&states, later), Some(later + base * 2));
    assert_eq!(earliest_deadline(&states, later + base * 2), None);
}

#[test]
fn other_kiss_codes_change_nothing() {
    let mut state = ServerState::default();
    assert!(!handle_kiss_of_death(
        &mut state,
        KissOfDeathCode::Init,
        "a",
        Duration::ZERO,
        Duration::from_secs(3600)
    ));
    assert_eq!(state, ServerState::default());
}

/// An honest server that is 2000 s ahead of the (network-synchronized but
/// wrong) local clock: its two answers carry the same signed offset, so
/// the second one confirms the large step and applies it.
#[task::test]
async fn an_honest_large_step_is_confirmed_by_a_second_answer() {
    let _lock = TEST_MUTEX.lock().await;
    let network = initialize().await;
    let time_manager = host_time_manager();
    set_network_clock(time_manager, T0);
    let client = Client::new(network, time_manager, None);

    // The honest server answers "now plus 2000 s" at answer time.
    let (ready, server_task) = spawn_scripted_server(
        [127, 0, 0, 1],
        move |request| {
            let now = time_manager.realtime_now().unwrap().as_nanos();
            alloc::vec![valid_answer(now + 2_000_000_000_000)(request)]
        },
        2,
    )
    .await;
    ready.wait().await;

    let configuration = test_configuration(&["127.0.0.1"]);
    let mut states = vec![ServerState::default()];
    let mut adapter = None;
    let mut dns_cache: Vec<DnsEntry> = Vec::new();
    let mut pending_step: Option<PendingStep> = None;

    let first = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(
        first,
        Attempt::Unconfirmed,
        "the first answer alone does not apply a 2000 s step: {first:?}"
    );
    let pending = pending_step.as_ref().expect("a step is pending");
    assert!(
        (pending.offset_nanos - 2_000_000_000_000).abs() < 1_000_000_000,
        "the pending step is the signed offset: {}",
        pending.offset_nanos
    );

    // Ten seconds pass: the local clock advances and the honest server
    // follows it, so the offset stays the same.
    set_network_clock(time_manager, T0 + 10_000_000_000);
    let second = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(
        second,
        Attempt::Synchronized(_),
        "the second answer confirms the step: {second:?}"
    );
    assert!(pending_step.is_none());
    server_task.join().await;
}

/// A server repeating one constant wrong time: the signed offset moves
/// with the local clock, so the second answer does not confirm it.
#[task::test]
async fn a_constant_wrong_time_is_not_confirmed() {
    let _lock = TEST_MUTEX.lock().await;
    let network = initialize().await;
    let time_manager = host_time_manager();
    set_network_clock(time_manager, T0);
    let client = Client::new(network, time_manager, None);

    // The attacker always answers the same frozen time, 5000 s ahead.
    let constant = T0 + 5_000_000_000_000;
    let (ready, server_task) = spawn_scripted_server(
        [127, 0, 0, 1],
        move |request| alloc::vec![valid_answer(constant)(request)],
        2,
    )
    .await;
    ready.wait().await;

    let configuration = test_configuration(&["127.0.0.1"]);
    let mut states = vec![ServerState::default()];
    let mut adapter = None;
    let mut dns_cache: Vec<DnsEntry> = Vec::new();
    let mut pending_step: Option<PendingStep> = None;

    let first = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(first, Attempt::Unconfirmed, "{first:?}");

    // Ten seconds pass: the constant answer is now 10 s further from the
    // local clock, outside the confirmation tolerance.
    set_network_clock(time_manager, T0 + 10_000_000_000);
    let second = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(
        second,
        Attempt::Unconfirmed,
        "a constant wrong time never confirms: {second:?}"
    );
    // The clock was not set to the wrong time.
    let realtime = time_manager.realtime_now().unwrap().as_nanos();
    assert!(
        (realtime - (T0 + 10_000_000_000)).abs() < 1_000_000_000,
        "the clock kept its own time: {realtime}"
    );
    server_task.join().await;
}

/// An in-range answer applies and clears the pending step, so a single
/// later large answer does not confirm at once.
#[task::test]
async fn an_in_range_answer_clears_the_pending_step() {
    let _lock = TEST_MUTEX.lock().await;
    let network = initialize().await;
    let time_manager = host_time_manager();
    set_network_clock(time_manager, T0);
    let client = Client::new(network, time_manager, None);

    // The server answers +2000 s, then in range, then +2000 s again.
    let calls = Cell::new(0usize);
    let (ready, server_task) = spawn_scripted_server(
        [127, 0, 0, 1],
        move |request| {
            let call = calls.get();
            calls.set(call + 1);
            let now = time_manager.realtime_now().unwrap().as_nanos();
            let offset = if call == 1 { 0 } else { 2000 };
            alloc::vec![valid_answer(now + offset * 1_000_000_000)(request)]
        },
        3,
    )
    .await;
    ready.wait().await;

    let configuration = test_configuration(&["127.0.0.1"]);
    let mut states = vec![ServerState::default()];
    let mut adapter = None;
    let mut dns_cache: Vec<DnsEntry> = Vec::new();
    let mut pending_step: Option<PendingStep> = None;

    let first = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(first, Attempt::Unconfirmed, "{first:?}");
    assert!(pending_step.is_some());

    let second = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(
        second,
        Attempt::Synchronized(_),
        "the in-range answer applies: {second:?}"
    );
    assert!(
        pending_step.is_none(),
        "the applied answer cleared the pending step"
    );

    let third = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(
        third,
        Attempt::Unconfirmed,
        "a single later large answer does not confirm without a pending step: {third:?}"
    );
    server_task.join().await;
}

/// The pending-step age limit is independent of the retry race: at the
/// smallest interval (60 s) it is twice the maximum retry delay, so a step
/// recorded one retry delay ago is not expired.
#[test]
fn the_pending_step_age_limit_beats_the_retry_race() {
    let minimum = Configuration {
        servers: vec![String::from("a")],
        resync_interval: Duration::from_secs(60),
    };
    let limit = pending_step_age_limit(&minimum);
    assert_eq!(limit, MAXIMUM_RETRY_DELAY * 2);
    assert!(
        limit > retry_delay(1),
        "the first retry delay comes before the expiry"
    );
    assert!(
        limit > MAXIMUM_RETRY_DELAY,
        "the longest retry delay comes before the expiry"
    );
    let pending = PendingStep {
        offset_nanos: 2_000_000_000_000,
        server: 0,
        address: None,
        recorded_at: Duration::ZERO,
    };
    assert!(!pending_step_expired(&pending, retry_delay(1), limit));
    assert!(!pending_step_expired(&pending, MAXIMUM_RETRY_DELAY, limit));
    assert!(!pending_step_expired(&pending, limit, limit));
    assert!(pending_step_expired(
        &pending,
        limit + Duration::from_secs(1),
        limit
    ));
    // At a larger interval the limit follows the interval, saturated.
    let large = Configuration {
        servers: vec![String::from("a")],
        resync_interval: Duration::from_secs(7 * 24 * 3600),
    };
    assert_eq!(
        pending_step_age_limit(&large),
        Duration::from_secs(2 * 7 * 24 * 3600)
    );
}

/// At the minimum resynchronization interval (60 s), a +2000 s step is
/// confirmed by the next attempt: the age limit (twice the maximum retry
/// delay) is far longer than the wait before that attempt.
#[task::test]
async fn a_large_step_confirms_at_the_minimum_interval() {
    let _lock = TEST_MUTEX.lock().await;
    let network = initialize().await;
    let time_manager = host_time_manager();
    set_network_clock(time_manager, T0);
    let client = Client::new(network, time_manager, None);

    // The server always answers 2000 s ahead of the current clock.
    let (ready, server_task) = spawn_scripted_server(
        [127, 0, 0, 1],
        move |request| {
            let now = time_manager.realtime_now().unwrap().as_nanos();
            alloc::vec![valid_answer(now + 2_000_000_000_000)(request)]
        },
        2,
    )
    .await;
    ready.wait().await;

    // resync_interval_seconds = 60, the clamped minimum.
    let configuration = Box::leak(Box::new(Configuration {
        servers: vec![String::from("127.0.0.1")],
        resync_interval: Duration::from_secs(60),
    }));
    let mut states = vec![ServerState::default()];
    let mut adapter = None;
    let mut dns_cache: Vec<DnsEntry> = Vec::new();
    let mut pending_step: Option<PendingStep> = None;

    let first = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(first, Attempt::Unconfirmed, "{first:?}");
    assert!(pending_step.is_some());

    // The next attempt (after one retry delay in the real loop) confirms.
    let second = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(
        second,
        Attempt::Synchronized(_),
        "the step confirms at the minimum interval: {second:?}"
    );
    assert!(pending_step.is_none());
    server_task.join().await;
}

/// A RATE kiss of death defers the next attempt until the deadline.
#[task::test]
async fn a_rate_kiss_defers_the_next_attempt() {
    let _lock = TEST_MUTEX.lock().await;
    let network = initialize().await;
    let time_manager = host_time_manager();
    let client = Client::new(network, time_manager, None);

    let kod = |request: [u8; 48]| {
        let mut response = [0u8; 48];
        response[0] = 0x24 | (3 << 6);
        response[1] = 0; // stratum 0: kiss of death
        response[12..16].copy_from_slice(b"RATE");
        response[24..32].copy_from_slice(&request[40..48]);
        response[40..48].copy_from_slice(&request[40..48]);
        alloc::vec![response]
    };
    let (ready, server_task) = spawn_scripted_server([127, 0, 0, 1], kod, 1).await;
    ready.wait().await;

    let configuration = test_configuration(&["127.0.0.1"]);
    let mut states = vec![ServerState::default()];
    let mut adapter = None;
    let mut dns_cache: Vec<DnsEntry> = Vec::new();
    let mut pending_step: Option<PendingStep> = None;

    let first = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(
        first,
        Attempt::Failed(Failure::Protocol(SntpError::KissOfDeath(
            KissOfDeathCode::Rate
        ))),
        "{first:?}"
    );
    server_task.join().await;

    let before = time_manager.monotonic_now();
    let second = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    match second {
        Attempt::Deferred(deadline) => {
            assert!(deadline > before, "the deadline is in the future");
            assert_eq!(deadline, states[0].not_before.unwrap());
            // Roughly the doubled interval from the kiss of death.
            assert!(deadline - before >= Duration::from_secs(7199));
        }
        other => panic!("expected a deferred attempt, got {other:?}"),
    }
}

/// A failed exchange drops the cached resolution of the name; a successful
/// one keeps it.
#[task::test]
async fn a_failed_exchange_drops_the_dns_cache_entry() {
    let _lock = TEST_MUTEX.lock().await;
    let network = initialize().await;
    let time_manager = host_time_manager();
    let client = Client::new(network, time_manager, None);

    // The first answer is garbage (mode 5), the second is valid.
    let calls = Cell::new(0usize);
    let (ready, server_task) = spawn_scripted_server(
        [127, 0, 0, 1],
        move |request| {
            if calls.get() == 0 {
                calls.set(1);
                let mut response = valid_answer(T0)(request);
                response[0] = 0x25; // mode 5: rejected by sntpc
                alloc::vec![response]
            } else {
                alloc::vec![valid_answer(T0)(request)]
            }
        },
        2,
    )
    .await;
    ready.wait().await;

    let configuration = test_configuration(&["127.0.0.1"]);
    let mut states = vec![ServerState::default()];
    let mut adapter = None;
    let mut dns_cache: Vec<DnsEntry> = Vec::new();
    let mut pending_step: Option<PendingStep> = None;

    let first = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(first, Attempt::Failed(_), "{first:?}");
    assert!(
        dns_cache.is_empty(),
        "the failed exchange dropped the cached resolution"
    );

    let second = attempt(
        &client,
        network,
        time_manager,
        configuration,
        &mut states,
        &mut adapter,
        &mut dns_cache,
        &mut pending_step,
    )
    .await;
    assert_matches!(second, Attempt::Synchronized(_), "{second:?}");
    assert_eq!(dns_cache.len(), 1, "the success cached the resolution");
    server_task.join().await;
}

/// Without an answer, the next attempt gets a new socket, which can use
/// another interface.
#[task::test]
async fn an_attempt_without_an_answer_drops_the_socket() {
    let _lock = TEST_MUTEX.lock().await;
    let network = initialize().await;
    let time_manager = host_time_manager();
    let client = Client::new(network, time_manager, None);
    let (ready, server_task) = spawn_scripted_server([127, 0, 0, 1], |_| Vec::new(), 1).await;
    ready.wait().await;

    let mut adapter = None;
    client.ensure_socket(&mut adapter).await.unwrap();
    assert!(adapter.is_some());

    let result = attempt(
        &client,
        network,
        time_manager,
        test_configuration(&["127.0.0.1"]),
        &mut [ServerState::default()],
        &mut adapter,
        &mut Vec::new(),
        &mut None,
    )
    .await;
    assert_matches!(result, Attempt::Failed(Failure::TimedOut), "{result:?}");
    assert!(adapter.is_none());
    server_task.join().await;
}

/// The service task itself, not only one attempt, retries soon after a first
/// answer that it rejects, sets the clock and keeps running.
#[task::test]
async fn the_service_loop_retries_soon_and_synchronizes_the_clock() {
    use embassy_futures::select::{Either, select};

    let _lock = TEST_MUTEX.lock().await;
    let network = initialize().await;
    let time_manager = host_time_manager();
    let calls = Cell::new(0usize);
    let (ready, server_task) = spawn_scripted_server(
        [127, 0, 0, 1],
        move |request| {
            let mut response = valid_answer(T0)(request);
            if calls.replace(calls.get() + 1) == 0 {
                response[0] = 0x25; // mode 5: rejected by sntpc
            }
            vec![response]
        },
        2,
    )
    .await;
    ready.wait().await;

    let service = run(
        network,
        time_manager,
        test_configuration(&["127.0.0.1"]),
        Timestamp::from_seconds(0),
    );
    // The test clock starts with a synchronization from the host.
    let source = || {
        time_manager
            .synchronization()
            .map(|synchronization| synchronization.source)
    };
    assert_eq!(source(), Some(ClockSource::Host));
    let synchronized = async {
        while source() != Some(ClockSource::Network) {
            task::sleep(Duration::from_millis(10)).await;
        }
    };
    // Up to 2 s before the first query and 17 s before the retry. The delay
    // after the first synchronization is 60 s or more.
    let limit = task::sleep(Duration::from_secs(40));
    let result = select(service, select(synchronized, limit)).await;
    let succeeded = matches!(result, Either::Second(Either::First(())));
    if !succeeded {
        // The server ends after two requests. Send them, so that this server
        // does not answer the next test.
        let client = Client::new(network, time_manager, None);
        let mut adapter = None;
        let socket = client.ensure_socket(&mut adapter).await.unwrap();
        for _ in 0..2 {
            let _ = client
                .exchange_addresses(&[IpAddr::from([127, 0, 0, 1])], socket)
                .await;
        }
    }
    server_task.join().await;
    assert!(
        succeeded,
        "the service did not set the clock, or it ended: {:?}",
        source()
    );
}
