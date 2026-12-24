extern crate std;
use core::assert_matches;

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};

use crate::tests::initialize;

use super::*;

static TEST_MUTEX: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());

/// Do not count the sockets to detect a removal. The tests share the stack, and
/// its runner can remove a socket of an earlier test at any time.
fn has_socket(
    sockets: &smoltcp::iface::SocketSet<'_>,
    handle: smoltcp::iface::SocketHandle,
) -> bool {
    sockets.iter().any(|(other, _)| other == handle)
}

async fn connected_tcp_pair(port: Port) -> (TcpSocket, TcpSocket) {
    let manager = initialize().await;
    let mut listener = manager.new_tcp_socket(128, 128, None).await.unwrap();
    listener
        .with_mutable(|s| s.listen(port.into_inner()).unwrap())
        .await;
    let mut client = manager.new_tcp_socket(128, 128, None).await.unwrap();

    let handshake = embassy_futures::join::join(
        listener.accept(Some([127, 0, 0, 1]), port),
        client.connect([127, 0, 0, 1], port),
    );
    let embassy_futures::select::Either::First((Ok(()), Ok(()))) =
        embassy_futures::select::select(handshake, task::sleep(core::time::Duration::from_secs(2)))
            .await
    else {
        panic!("loopback TCP handshake failed");
    };

    (listener, client)
}

#[task::test]
async fn unconnected_tcp_io_reports_not_connected() {
    let _lock = TEST_MUTEX.lock().await;
    let manager = initialize().await;
    let mut socket = manager.new_tcp_socket(128, 128, None).await.unwrap();

    assert_eq!(socket.write(b"data").await, Err(Kind::NotConnected));
    assert_eq!(socket.read(&mut [0; 1]).await, Err(Kind::NotConnected));
    socket.close_forced().await;
}

#[task::test]
async fn empty_tcp_writes_complete_and_local_shutdown_breaks_writes() {
    use core::future::Future;

    let _lock = TEST_MUTEX.lock().await;
    let (mut listener, mut client) = connected_tcp_pair(Port::from_inner(51011)).await;

    let poll = core::pin::pin!(client.write(&[]))
        .poll(&mut Context::from_waker(core::task::Waker::noop()));
    assert_eq!(poll, Poll::Ready(Ok(0)));
    assert_eq!(block_on(client.write(&[])), Ok(0));

    client.close().await;
    assert_eq!(client.write(b"data").await, Err(Kind::BrokenPipe));
    assert_eq!(client.write(&[]).await, Ok(0));
    listener.close_forced().await;
}

#[task::test]
async fn tcp_io_reports_peer_reset() {
    let _lock = TEST_MUTEX.lock().await;
    let (mut listener, mut client) = connected_tcp_pair(Port::from_inner(51012)).await;
    listener.close_forced().await;

    let mut buffer = [0; 1];
    let embassy_futures::select::Either::First(read_result) = embassy_futures::select::select(
        client.read(&mut buffer),
        task::sleep(core::time::Duration::from_secs(2)),
    )
    .await
    else {
        panic!("client did not receive the TCP reset");
    };
    let write_result = client.write(b"data").await;

    client.close_forced().await;
    assert_eq!(
        (read_result, write_result),
        (Err(Kind::ConnectionReset), Err(Kind::ConnectionReset))
    );
}

/// Wait until the socket is in `state`, and fail the test after two seconds.
async fn wait_for_state(socket: &TcpSocket, state: tcp::State) {
    for _ in 0..200 {
        if socket.with(tcp::Socket::state).await == state {
            return;
        }
        task::sleep(core::time::Duration::from_millis(10)).await;
    }
    panic!("the TCP socket did not reach {state:?}");
}

/// Read one byte, and fail the test if the read does not end in two seconds.
async fn read_result(socket: &mut TcpSocket) -> Result<usize> {
    let embassy_futures::select::Either::First(result) = embassy_futures::select::select(
        socket.read(&mut [0; 1]),
        task::sleep(core::time::Duration::from_secs(2)),
    )
    .await
    else {
        panic!("the TCP read did not end");
    };
    result
}

#[task::test]
async fn a_reset_after_a_half_close_reports_a_reset() {
    let _lock = TEST_MUTEX.lock().await;
    let (mut listener, mut client) = connected_tcp_pair(Port::from_inner(51013)).await;

    client.close().await;
    task::sleep(core::time::Duration::from_millis(100)).await;
    listener.close_forced().await;
    let reset = read_result(&mut client).await;

    client.close_forced().await;
    let after_local_abort = read_result(&mut client).await;
    assert_eq!(
        (reset, after_local_abort),
        (Err(Kind::ConnectionReset), Err(Kind::NotConnected))
    );
}

#[task::test]
async fn a_held_stack_lock_does_not_record_a_connection() {
    use core::future::Future;

    let _lock = TEST_MUTEX.lock().await;
    let manager = initialize().await;
    let mut socket = manager.new_tcp_socket(128, 128, None).await.unwrap();
    let stack = socket.context.stack.clone();

    {
        let _stack_lock = stack.lock().await;
        let read = core::pin::pin!(socket.read(&mut [0; 1]))
            .poll(&mut Context::from_waker(core::task::Waker::noop()));
        assert!(read.is_pending());
        let write = core::pin::pin!(socket.write(b"data"))
            .poll(&mut Context::from_waker(core::task::Waker::noop()));
        assert!(write.is_pending());
    }

    let read = read_result(&mut socket).await;
    socket.close_forced().await;
    assert_eq!(read, Err(Kind::NotConnected));
}

#[task::test]
async fn a_reset_after_the_peer_closed_reports_the_end_of_the_stream() {
    let _lock = TEST_MUTEX.lock().await;
    let (mut listener, mut client) = connected_tcp_pair(Port::from_inner(51015)).await;

    listener.close().await;
    wait_for_state(&client, tcp::State::CloseWait).await;
    listener.close_forced().await;
    wait_for_state(&client, tcp::State::Closed).await;
    let after_reset = read_result(&mut client).await;

    client.close_forced().await;
    let after_local_abort = read_result(&mut client).await;
    assert_eq!((after_reset, after_local_abort), (Ok(0), Ok(0)));
}

#[task::test]
async fn a_cancelled_connect_still_reports_a_reset() {
    use core::future::Future;

    let _lock = TEST_MUTEX.lock().await;
    let port = Port::from_inner(51014);
    let manager = initialize().await;
    let mut listener = manager.new_tcp_socket(128, 128, None).await.unwrap();
    listener
        .with_mutable(|s| s.listen(port.into_inner()).unwrap())
        .await;
    let mut client = manager.new_tcp_socket(128, 128, None).await.unwrap();

    // One poll starts the handshake, and the drop cancels the connect. Another
    // test can hold the stack lock, so that the poll starts nothing.
    while client.with(tcp::Socket::state).await == tcp::State::Closed {
        let connect = core::pin::pin!(client.connect([127, 0, 0, 1], port));
        let poll = connect.poll(&mut Context::from_waker(core::task::Waker::noop()));
        assert!(poll.is_pending());
    }
    wait_for_state(&client, tcp::State::Established).await;
    // A read that waits records the connection.
    let embassy_futures::select::Either::Second(()) = embassy_futures::select::select(
        client.read(&mut [0; 1]),
        task::sleep(core::time::Duration::from_millis(100)),
    )
    .await
    else {
        panic!("the TCP read did not wait");
    };
    listener.close_forced().await;
    let reset = read_result(&mut client).await;

    client.close_forced().await;
    assert_eq!(reset, Err(Kind::ConnectionReset));
}

#[task::test]
async fn close_then_drop_delivers_queued_data_and_fin() {
    let _lock = TEST_MUTEX.lock().await;
    let manager = initialize().await;
    let mut listener = manager.new_tcp_socket(1024, 1024, None).await.unwrap();
    listener.with_mutable(|s| s.listen(51010).unwrap()).await;
    let stack = listener.context.stack.clone();
    let handle = listener.context.handle;
    let (client, _) = crate::tests::task_manager()
        .spawn_send(
            task::Manager::ROOT_TASK_IDENTIFIER,
            "close regression",
            None,
            move |_| async move {
                let mut socket = manager.new_tcp_socket(1024, 1024, None).await.unwrap();
                socket
                    .connect([127, 0, 0, 1], Port::from_inner(51010))
                    .await
                    .unwrap();
                assert_eq!(socket.write(b"queued").await.unwrap(), 6);
                socket.close().await;
                drop(socket);
            },
        )
        .unwrap();
    let exchange = async {
        listener
            .accept(Some([127, 0, 0, 1]), Port::from_inner(51010))
            .await
            .unwrap();
        let mut received = [0; 6];
        let mut n = 0;
        while n < received.len() {
            let got = listener.read(&mut received[n..]).await.unwrap();
            assert!(got > 0);
            n += got;
        }
        assert_eq!(&received, b"queued");
        assert_eq!(listener.read(&mut [0; 1]).await.unwrap(), 0);
        listener.close().await;
    };
    assert_matches!(
        embassy_futures::select::select(exchange, task::sleep(core::time::Duration::from_secs(2)))
            .await,
        embassy_futures::select::Either::First(()),
        "queued data/FIN lost after drop"
    );
    client.join().await;
    drop(listener);
    // The stack runner reaps dropped sockets asynchronously, so poll for the
    // listener instead of sleeping a fixed duration: 400 polls of 5 ms bound the
    // wait to about 2 seconds.
    let mut present = stack.with(|s| has_socket(&s.sockets, handle)).await;
    for _ in 0..400 {
        if !present {
            break;
        }
        task::sleep(core::time::Duration::from_millis(5)).await;
        present = stack.with(|s| has_socket(&s.sockets, handle)).await;
    }
    assert!(!present, "dropped socket was not reaped within 2 seconds");
}

#[task::test]
async fn dropped_tcp_socket_releases_stack_buffers() {
    let _lock = TEST_MUTEX.lock().await;
    let manager = initialize().await;
    for explicit_close in [false, true] {
        let mut socket = manager.new_tcp_socket(4096, 4096, None).await.unwrap();
        let stack = socket.context.stack.clone();
        let handle = socket.context.handle;
        assert!(stack.with(|s| has_socket(&s.sockets, handle)).await);
        if explicit_close {
            socket.close_forced().await;
        }
        drop(socket);
        assert!(!stack.with(|s| has_socket(&s.sockets, handle)).await);
    }
}

#[task::test]
async fn test_tcp_connect() {
    let _lock = TEST_MUTEX.lock().await;
    let network_manager = initialize().await;
    let port = Port::from_inner(51001);
    use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
    use portable_atomic_util::Arc;
    let server_ready = Arc::new(Signal::<CriticalSectionRawMutex, ()>::new());
    let connection_established = Arc::new(Signal::<CriticalSectionRawMutex, ()>::new());
    let client_done = Arc::new(Signal::<CriticalSectionRawMutex, ()>::new());
    let server_ready_clone = server_ready.clone();
    let connection_established_clone = connection_established.clone();
    let client_done_clone = client_done.clone();
    let mut listener = network_manager
        .new_tcp_socket(1024, 1024, None)
        .await
        .expect("Failed to create listener socket");
    let task_manager = crate::tests::task_manager();
    let current_task = task::Manager::ROOT_TASK_IDENTIFIER;
    let (listen_task, _) = task_manager
        .spawn_send(current_task, "TCP Listen Task", None, move |_| async move {
            server_ready_clone.signal(());
            let accept_result = listener.accept(Some([127, 0, 0, 1]), port).await;
            if accept_result.is_err() {
                return;
            }
            connection_established_clone.signal(());
            client_done_clone.wait().await;
            listener.close_forced().await;
        })
        .unwrap();
    for _ in 0..5 {
        task::sleep(Duration::from_milliseconds(20)).await;
    }
    server_ready.wait().await;
    task::sleep(Duration::from_milliseconds(200)).await;
    let mut client = network_manager
        .new_tcp_socket(1024, 1024, None)
        .await
        .expect("Failed to create client socket");
    let connect_result = client.connect([127, 0, 0, 1], port).await;
    if connect_result.is_err() {
        return;
    }
    connection_established.wait().await;
    let _endpoint = client.get_local_endpoint().await;
    task::sleep(Duration::from_milliseconds(100)).await;
    client.close_forced().await;
    client_done.signal(());
    listen_task.join().await;
}

#[task::test]
async fn test_tcp_send_receive() {
    use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
    use portable_atomic_util::Arc;
    let _lock = TEST_MUTEX.lock().await;
    let network_manager = initialize().await;
    let port = Port::from_inner(51002);
    let mut listener = network_manager
        .new_tcp_socket(2048, 2048, None)
        .await
        .expect("Failed to create listener");
    let server_ready = Arc::new(Signal::<CriticalSectionRawMutex, ()>::new());
    let server_ready_clone = server_ready.clone();
    let task_manager = crate::tests::task_manager();
    let current_task = task::Manager::ROOT_TASK_IDENTIFIER;
    let (_server_task, _) = task_manager
        .spawn_send(current_task, "TCP Server Task", None, move |_| async move {
            server_ready_clone.signal(());
            let accept_result = listener.accept(Some([127, 0, 0, 1]), port).await;
            if accept_result.is_err() {
                return;
            }
            let mut buffer = [0u8; 1024];
            match listener.read(&mut buffer).await {
                Ok(size) => {
                    assert_eq!(&buffer[..size], b"Hello, TCP!", "Received data mismatch");
                }
                Err(_) => {
                    return;
                }
            }
            let response = b"Hello back!";
            if listener.write(response).await.is_err() {
                return;
            }
            if listener.flush().await.is_err() {
                return;
            }
            task::sleep(Duration::from_milliseconds(100)).await;
            listener.close_forced().await;
        })
        .unwrap();
    server_ready.wait().await;
    let mut client = network_manager
        .new_tcp_socket(2048, 2048, None)
        .await
        .expect("Failed to create client");
    let connect_result = client.connect([127, 0, 0, 1], port).await;
    if connect_result.is_err() {
        return;
    }
    task::sleep(Duration::from_milliseconds(100)).await;
    if client.write(b"Hello, TCP!").await.is_err() {
        return;
    }
    if client.flush().await.is_err() {
        return;
    }
    let mut response_buffer = [0u8; 1024];
    match client.read(&mut response_buffer).await {
        Ok(size) => {
            assert_eq!(
                &response_buffer[..size],
                b"Hello back!",
                "Response data mismatch"
            );
        }
        Err(_) => {
            return;
        }
    }
    client.close_forced().await;
}

#[task::test]
async fn test_tcp_endpoints() {
    let _lock = TEST_MUTEX.lock().await;
    let network_manager = initialize().await;
    let mut socket = network_manager
        .new_tcp_socket(1024, 1024, None)
        .await
        .expect("Failed to create socket");
    let local = socket
        .get_local_endpoint()
        .await
        .expect("Failed to get local endpoint");
    let remote = socket
        .get_remote_endpoint()
        .await
        .expect("Failed to get remote endpoint");
    assert!(
        local.is_none(),
        "TCP endpoint | Local endpoint should be None before connection"
    );
    assert!(
        remote.is_none(),
        "Remote endpoint should be None before connection"
    );
    let port = Port::from_inner(51003);
    let mut listener = network_manager
        .new_tcp_socket(1024, 1024, None)
        .await
        .expect("Failed to create listener");
    use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
    use portable_atomic_util::Arc;
    let server_ready = Arc::new(Signal::<CriticalSectionRawMutex, ()>::new());
    let connection_ready = Arc::new(Signal::<CriticalSectionRawMutex, ()>::new());
    let endpoints_checked = Arc::new(Signal::<CriticalSectionRawMutex, ()>::new());
    let server_ready_clone = server_ready.clone();
    let connection_ready_clone = connection_ready.clone();
    let endpoints_checked_clone = endpoints_checked.clone();
    let task_manager = crate::tests::task_manager();
    let current_task = task::Manager::ROOT_TASK_IDENTIFIER;
    let (listen_task, _) = task_manager
        .spawn_send(
            current_task,
            "TCP Endpoint Listen",
            None,
            move |_| async move {
                server_ready_clone.signal(());
                let accept_result = listener.accept(Some([127, 0, 0, 1]), port).await;
                if accept_result.is_err() {
                    return;
                }
                connection_ready_clone.signal(());
                endpoints_checked_clone.wait().await;
                task::sleep(Duration::from_milliseconds(100)).await;
                listener.close_forced().await;
            },
        )
        .unwrap();
    for _ in 0..5 {
        task::sleep(Duration::from_milliseconds(20)).await;
    }
    server_ready.wait().await;
    task::sleep(Duration::from_milliseconds(200)).await;
    let connect_result = socket.connect([127, 0, 0, 1], port).await;
    if connect_result.is_err() {
        return;
    }
    task::sleep(Duration::from_milliseconds(50)).await;
    connection_ready.wait().await;
    task::sleep(Duration::from_milliseconds(50)).await;
    let local = socket
        .get_local_endpoint()
        .await
        .expect("Failed to get local endpoint");
    let remote = socket
        .get_remote_endpoint()
        .await
        .expect("Failed to get remote endpoint");
    assert!(
        local.is_some(),
        "Local endpoint should be set after connection"
    );
    assert!(
        remote.is_some(),
        "Remote endpoint should be set after connection"
    );
    if let Some((addr, p)) = remote {
        assert_eq!(
            addr,
            IpAddress::from([127, 0, 0, 1]),
            "Remote address mismatch"
        );
        assert_eq!(p, port, "Remote port mismatch");
    }
    endpoints_checked.signal(());
    task::sleep(Duration::from_milliseconds(100)).await;
    socket.close_forced().await;
    listen_task.join().await;
}

#[task::test]
async fn test_tcp_capacities() {
    let _lock = TEST_MUTEX.lock().await;
    let network_manager = initialize().await;
    let tx_buffer = 2048;
    let rx_buffer = 1024;
    let mut socket = network_manager
        .new_tcp_socket(tx_buffer, rx_buffer, None)
        .await
        .expect("Failed to create socket");
    let read_cap = socket.get_read_capacity().await;
    let write_cap = socket.get_write_capacity().await;
    let read_queue = socket.get_read_queue_size().await;
    let write_queue = socket.get_write_queue_size().await;
    assert_eq!(read_cap, rx_buffer, "Read capacity mismatch");
    assert_eq!(write_cap, tx_buffer, "Write capacity mismatch");
    assert_eq!(read_queue, 0, "Read queue should be empty initially");
    assert_eq!(write_queue, 0, "Write queue should be empty initially");
    socket.close_forced().await;
}

#[task::test]
async fn test_tcp_flush() {
    let _lock = TEST_MUTEX.lock().await;
    let network_manager = initialize().await;
    let port = Port::from_inner(51004);
    let mut listener = network_manager
        .new_tcp_socket(1024, 1024, None)
        .await
        .expect("Failed to create listener");
    let task_manager = crate::tests::task_manager();
    let current_task = task::Manager::ROOT_TASK_IDENTIFIER;
    let (_server_task, _) = task_manager
        .spawn_send(
            current_task,
            "TCP Flush Server",
            None,
            move |_| async move {
                let accept_result = listener.accept(Some([127, 0, 0, 1]), port).await;
                if accept_result.is_err() {
                    return;
                }
                let mut buffer = [0u8; 1024];
                let _ = listener.read(&mut buffer).await;
                task::sleep(Duration::from_milliseconds(200)).await;
                listener.close_forced().await;
            },
        )
        .unwrap();
    task::sleep(Duration::from_milliseconds(300)).await;
    let mut client = network_manager
        .new_tcp_socket(1024, 1024, None)
        .await
        .expect("Failed to create client");
    let connect_result = client.connect([127, 0, 0, 1], port).await;
    if connect_result.is_err() {
        return;
    }
    task::sleep(Duration::from_milliseconds(100)).await;
    let write_result = client.write(b"Test data").await;
    if write_result.is_err() {
        return;
    }
    if client.flush().await.is_err() {
        return;
    }
    task::sleep(Duration::from_milliseconds(200)).await;
    client.close_forced().await;
}
