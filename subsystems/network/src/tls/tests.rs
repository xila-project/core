use super::*;

#[test]
fn the_read_buffer_holds_a_full_tls_record() {
    assert_eq!(RECEIVE_CAPACITY, 16_645);
}

#[test]
fn an_unsigned_bucket_is_rejected() {
    let key = ed25519_dalek::SigningKey::from_bytes(&[42; 32]).verifying_key();
    assert_eq!(
        anchors::verify_bucket(&key, &[0; 32], b"unsigned").unwrap_err(),
        Kind::PermissionDenied
    );
}

struct FixedMonotonicClock;

impl time::MonotonicClock for FixedMonotonicClock {
    fn now(&self) -> Duration {
        Duration::ZERO
    }
}

fn set_clock(manager: &time::Manager<'_>, source: time::ClockSource, seconds: u64) {
    manager
        .set_realtime(time::RealtimeSample {
            timestamp: time::Timestamp::from_seconds(i64::try_from(seconds).unwrap()),
            source,
            resolution: Duration::from_secs(1),
            accuracy: None,
        })
        .unwrap();
}

#[test]
fn tls_rejects_unsynchronized_and_non_network_time() {
    let manager = &time::Manager::with_clock(&FixedMonotonicClock);
    let clock = Clock::new(manager, Some(100));
    assert_eq!(clock.current_time(), None);
    set_clock(manager, time::ClockSource::BuildDate, 100);
    assert_eq!(clock.current_time(), None);
    set_clock(manager, time::ClockSource::Host, 101);
    assert_eq!(clock.current_time(), None);
}

#[test]
fn tls_rejects_network_time_before_the_build_date() {
    let manager = &time::Manager::with_clock(&FixedMonotonicClock);
    let clock = Clock::new(manager, Some(100));
    set_clock(manager, time::ClockSource::Network, 99);
    assert_eq!(clock.current_time(), None);
    set_clock(manager, time::ClockSource::Network, 100);
    assert_eq!(clock.current_time().unwrap().as_secs(), 100);
}

#[test]
fn tls_accepts_a_clock_correction_down_to_the_verified_limit() {
    let manager = &time::Manager::with_clock(&FixedMonotonicClock);
    let clock = Clock::new(manager, Some(100));
    set_clock(manager, time::ClockSource::Network, 120);
    assert_eq!(clock.current_time().unwrap().as_secs(), 120);
    clock.raise(105);
    // The time 120 was not authenticated, so it is not a limit.
    set_clock(manager, time::ClockSource::Network, 105);
    assert_eq!(clock.current_time().unwrap().as_secs(), 105);
    set_clock(manager, time::ClockSource::Network, 104);
    assert_eq!(clock.current_time(), None);
    set_clock(manager, time::ClockSource::Manual, 130);
    assert_eq!(clock.current_time(), None);
}

#[cfg(not(any(target_os = "none", target_family = "wasm")))]
pub(crate) mod native {
    use super::super::handshake::{MAXIMUM_CERTIFICATE_BYTES, MAXIMUM_CERTIFICATES};
    use super::*;
    use crate::configuration_file::{read_text, replace_text};
    use alloc::{
        format,
        string::{String, ToString},
        vec,
    };
    use ed25519_dalek::{Signer, SigningKey};
    use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
    use file_system::Path;
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, KeyUsagePurpose};
    use rustls::{
        ContentType, ServerConfig, ServerConnection, StreamOwned,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer, TrustAnchor},
    };
    use sha2::{Digest, Sha256};
    use std::{
        cell::{Cell, RefCell},
        io::{Read as _, Write as _},
        net::{TcpListener, TcpStream},
        thread,
    };
    use virtual_file_system::File;

    use crate::TcpSocket;

    /// The cryptographic provider of the test servers and clients.
    #[expect(
        deprecated,
        reason = "the test peers do not need post-quantum key exchange"
    )]
    fn test_provider() -> rustls::crypto::CryptoProvider {
        rustls::crypto::ring::default_provider()
    }

    /// A new 2,048-bit RSA key as PKCS #8.
    ///
    /// The search for the two primes takes a random time. Another thread does it, so that
    /// it does not count for the poll limit of the test.
    fn rsa_key() -> Vec<u8> {
        use rsa::pkcs8::EncodePrivateKey;
        thread::spawn(|| {
            let mut random = rand_core::UnwrapErr(getrandom::SysRng);
            let key = rsa::PrivateKey::new(&mut random, 2048).unwrap();
            key.to_pkcs8_der().unwrap().as_bytes().to_vec()
        })
        .join()
        .unwrap()
    }

    enum Chain {
        Standard,
        Padded(usize),
        TooManyCertificates,
        /// An intermediate with this PKCS #8 key in place of a new ECDSA key.
        Intermediate(Vec<u8>),
    }

    /// Held by each test that changes the trust store of the shared network manager.
    static TRUST_STORE: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());

    /// A service that trusts a new test server, for the tests of other network clients.
    pub(crate) struct TrustedServer {
        pub(crate) configuration: Arc<ServerConfig>,
        pub(crate) service: &'static Service,
        bucket: alloc::string::String,
        created: alloc::vec::Vec<&'static str>,
        _guard: embassy_sync::mutex::MutexGuard<'static, CriticalSectionRawMutex, ()>,
    }

    impl TrustedServer {
        pub(crate) async fn install(manager: &'static crate::Manager) -> Self {
            let guard = TRUST_STORE.lock().await;
            let file_system = manager.tls_file_system();
            let signing_key = SigningKey::from_bytes(&[33; 32]);
            let policy = TrustPolicy::new(signing_key.verifying_key().to_bytes(), None).unwrap();
            let clock = crate::sntp::support::host_time_manager();
            set_clock(
                clock,
                time::ClockSource::Network,
                u64::try_from(clock.realtime_now().unwrap().as_nanos() / 1_000_000_000).unwrap(),
            );
            let service = alloc::boxed::Box::leak(alloc::boxed::Box::new(
                Service::new(manager, clock, policy, NonZeroUsize::MIN).unwrap(),
            ));
            let fixture = Fixture::new(
                KeyPair::generate().unwrap(),
                KeyPair::generate().unwrap(),
                false,
                false,
            );
            let mut created = alloc::vec::Vec::new();
            for path in ["/system/trust", anchors::DIRECTORY] {
                match file_system
                    .create_directory(ROOT_TASK, &Path::from_str(path))
                    .await
                {
                    Ok(()) => created.push(path),
                    Err(error) => assert_eq!(error, Kind::AlreadyExists),
                }
                file_system
                    .set_permissions(
                        ROOT_TASK,
                        Path::from_str(path),
                        file_system::Permissions::from_octal(0o755).unwrap(),
                    )
                    .await
                    .unwrap();
            }
            let anchor = webpki::anchor_from_trusted_cert(&fixture.authority).unwrap();
            let hash = write_bucket(file_system, &anchor, &signing_key, true).await;
            Self {
                configuration: fixture.connection,
                service,
                bucket: bucket_path(&hash),
                created,
                _guard: guard,
            }
        }

        /// Give the trust store back in its previous state.
        pub(crate) async fn remove(self, manager: &crate::Manager) {
            let file_system = manager.tls_file_system();
            for path in [self.bucket.as_str(), minimum_time::PATH] {
                match file_system.remove(ROOT_TASK, &Path::from_str(path)).await {
                    Ok(()) | Err(Kind::NotFound) => {}
                    Err(error) => panic!("{path}: {error}"),
                }
            }
            for path in self.created.iter().rev() {
                file_system
                    .remove(ROOT_TASK, &Path::from_str(path))
                    .await
                    .unwrap();
            }
        }
    }

    struct Fixture {
        authority: CertificateDer<'static>,
        connection: Arc<ServerConfig>,
    }

    impl Fixture {
        fn new(key: KeyPair, leaf_key: KeyPair, fragment: bool, expired: bool) -> Self {
            Self::with_key_usage(
                key,
                leaf_key,
                fragment,
                expired,
                vec![],
                KeyUsagePurpose::KeyCertSign,
                Chain::Standard,
            )
        }

        fn with_key_usage(
            key: KeyPair,
            leaf_key: KeyPair,
            fragment: bool,
            expired: bool,
            leaf_usage: Vec<KeyUsagePurpose>,
            intermediate_usage: KeyUsagePurpose,
            chain: Chain,
        ) -> Self {
            let mut root = CertificateParams::default();
            root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            root.key_usages = vec![KeyUsagePurpose::KeyCertSign];
            let root_certificate = root.self_signed(&key).unwrap();
            let authority = root_certificate.der().clone();
            let issuer = Issuer::new(root, key);

            let mut intermediate = CertificateParams::default();
            intermediate
                .distinguished_name
                .push(rcgen::DnType::CommonName, "TLS test intermediate");
            intermediate.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
            intermediate.key_usages = vec![intermediate_usage];
            let key = match &chain {
                Chain::Intermediate(der) => {
                    KeyPair::try_from(&PrivatePkcs8KeyDer::from(der.as_slice())).unwrap()
                }
                _ => KeyPair::generate().unwrap(),
            };
            let intermediate_certificate = intermediate.signed_by(&key, &issuer).unwrap();
            let issuer = Issuer::new(intermediate, key);

            let mut leaf =
                CertificateParams::new(["localhost".into(), "127.0.0.1".into()]).unwrap();
            leaf.key_usages = leaf_usage;
            leaf.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
            if expired {
                leaf.not_after = rcgen::date_time_ymd(2020, 1, 1);
            }
            if let Chain::Padded(target_bytes) = chain {
                let unpadded = leaf.signed_by(&leaf_key, &issuer).unwrap();
                // Leave room for the extension's ASN.1 headers and enclosing lengths.
                let padding =
                    target_bytes - unpadded.der().len() - intermediate_certificate.der().len() - 24;
                leaf.custom_extensions
                    .push(rcgen::CustomExtension::from_oid_content(
                        &[1, 2, 3, 4, 5],
                        vec![0; padding],
                    ));
            }
            let leaf = leaf.signed_by(&leaf_key, &issuer).unwrap();
            let mut certificates = vec![leaf.der().clone(), intermediate_certificate.der().clone()];
            if let Chain::Padded(target_bytes) = chain {
                let total: usize = certificates
                    .iter()
                    .map(|certificate| certificate.len())
                    .sum();
                assert!(total.abs_diff(target_bytes) <= 16, "{total}");
            }
            if let Chain::TooManyCertificates = chain {
                certificates.resize(
                    MAXIMUM_CERTIFICATES + 1,
                    intermediate_certificate.der().clone(),
                );
            }
            let mut connection = ServerConfig::builder_with_provider(Arc::new(test_provider()))
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    certificates,
                    PrivatePkcs8KeyDer::from(leaf_key.serialize_der()).into(),
                )
                .unwrap();
            connection.max_fragment_size = fragment.then_some(512);
            connection.send_tls13_tickets = 0;
            connection.enable_secret_extraction = true;
            Self {
                authority,
                connection: Arc::new(connection),
            }
        }

        fn start(&self) -> (HostSocket, thread::JoinHandle<()>) {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            client
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let config = self.connection.clone();
            let server = thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut stream = StreamOwned::new(ServerConnection::new(config).unwrap(), socket);
                let mut request = [0; 18];
                if stream.read_exact(&mut request).is_ok() {
                    assert_eq!(&request, b"GET / HTTP/1.0\r\n\r\n");
                    stream.write_all(b"HTTP/1.0 200 OK\r\n\r\n").unwrap();
                    stream.write_all(&[37; 16 * 1024]).unwrap();
                    stream.conn.send_close_notify();
                    stream.flush().unwrap();
                }
            });
            (HostSocket(client), server)
        }
    }

    struct HostSocket(TcpStream);

    impl embedded_io::ErrorType for HostSocket {
        type Error = Kind;
    }

    impl embedded_io_async::Read for HostSocket {
        async fn read(&mut self, bytes: &mut [u8]) -> Result<usize> {
            // Exercise partial record reads across both the record header and body.
            let length = bytes.len().min(251);
            self.0
                .read(&mut bytes[..length])
                .map_err(|_| Kind::InputOutput)
        }
    }

    impl embedded_io_async::Write for HostSocket {
        async fn write(&mut self, bytes: &[u8]) -> Result<usize> {
            self.0
                .write(&bytes[..bytes.len().min(19)])
                .map_err(|_| Kind::InputOutput)
        }

        async fn flush(&mut self) -> Result<()> {
            self.0.flush().map_err(|_| Kind::InputOutput)
        }
    }

    /// A server in the memory of the test. The socket moves `budget` bytes. Then each
    /// operation waits.
    struct MemoryServer {
        connection: RefCell<ServerConnection>,
        /// Bytes for the client, before the bytes of `connection`.
        records: RefCell<Vec<u8>>,
        budget: Cell<usize>,
        /// Set after `Sealer::take`: `connection` cannot decrypt the client records.
        ignore_client: Cell<bool>,
    }

    impl MemoryServer {
        fn new(configuration: Arc<ServerConfig>) -> Self {
            Self {
                connection: RefCell::new(ServerConnection::new(configuration).unwrap()),
                records: RefCell::new(vec![]),
                budget: Cell::new(usize::MAX),
                ignore_client: Cell::new(false),
            }
        }

        /// Queue one TLS record, or more when `data` is too long for one.
        fn send(&self, data: &[u8]) {
            self.connection
                .borrow_mut()
                .writer()
                .write_all(data)
                .unwrap();
        }

        fn expect(&self, data: &[u8]) {
            let mut received = vec![0; data.len()];
            self.connection
                .borrow_mut()
                .reader()
                .read_exact(&mut received)
                .unwrap();
            assert_eq!(received, data);
        }

        async fn wait(&self, length: usize) -> usize {
            if self.budget.get() == 0 {
                core::future::pending::<()>().await;
            }
            length.min(self.budget.get())
        }
    }

    struct MemorySocket<'a>(&'a MemoryServer);

    impl embedded_io::ErrorType for MemorySocket<'_> {
        type Error = Kind;
    }

    impl embedded_io_async::Read for MemorySocket<'_> {
        async fn read(&mut self, bytes: &mut [u8]) -> Result<usize> {
            let length = self.0.wait(bytes.len()).await;
            let mut bytes = &mut bytes[..length];
            let mut records = self.0.records.borrow_mut();
            let count = if records.is_empty() {
                let mut connection = self.0.connection.borrow_mut();
                connection
                    .write_tls(&mut bytes)
                    .map_err(|_| Kind::InputOutput)?
            } else {
                let count = length.min(records.len());
                bytes[..count].copy_from_slice(&records[..count]);
                records.drain(..count);
                count
            };
            self.0.budget.set(self.0.budget.get() - count);
            Ok(count)
        }
    }

    impl embedded_io_async::Write for MemorySocket<'_> {
        async fn write(&mut self, bytes: &[u8]) -> Result<usize> {
            let length = self.0.wait(bytes.len()).await;
            if self.0.ignore_client.get() {
                return Ok(length);
            }
            let mut connection = self.0.connection.borrow_mut();
            let count = connection.read_tls(&mut &bytes[..length]).unwrap();
            connection.process_new_packets().unwrap();
            self.0.budget.set(self.0.budget.get() - count);
            Ok(count)
        }

        async fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    /// A client session that completed the handshake.
    async fn memory_session<'a>(
        server: &'a MemoryServer,
        authority: CertificateDer<'static>,
    ) -> transport::Session<MemorySocket<'a>> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(authority).unwrap();
        let configuration = rustls::ClientConfig::builder_with_provider(Arc::new(test_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut session = transport::Session::new(
            MemorySocket(server),
            configuration,
            ServerName::try_from("localhost").unwrap(),
        )
        .unwrap();
        assert_eq!(session.write(b"ready").await, Ok(5));
        session.flush().await.unwrap();
        server.expect(b"ready");
        session
    }

    fn memory_fixture() -> (CertificateDer<'static>, MemoryServer) {
        let fixture = Fixture::new(
            KeyPair::generate().unwrap(),
            KeyPair::generate().unwrap(),
            false,
            false,
        );
        (fixture.authority, MemoryServer::new(fixture.connection))
    }

    /// Makes server records that the Rustls server cannot make.
    struct Sealer {
        cipher: aes_gcm::Aes256Gcm,
        iv: [u8; 12],
        sequence: u64,
    }

    impl Sealer {
        /// Take the keys of the server. Send only records of this value after it.
        fn take(server: &MemoryServer) -> Self {
            use aes_gcm::KeyInit;

            let other = memory_fixture().1.connection.into_inner();
            let connection = server.connection.replace(other);
            server.ignore_client.set(true);
            let (sequence, secrets) = connection.dangerous_extract_secrets().unwrap().tx;
            let rustls::ConnectionTrafficSecrets::Aes256Gcm { key, iv } = secrets else {
                panic!("the test provider prefers AES-256-GCM");
            };
            Self {
                cipher: aes_gcm::Aes256Gcm::new_from_slice(key.as_ref()).unwrap(),
                iv: iv.as_ref().try_into().unwrap(),
                sequence,
            }
        }

        fn seal(&mut self, content: ContentType, data: &[u8], padding: usize) -> Vec<u8> {
            use aes_gcm::aead::AeadInOut;

            let length = data.len() + 1 + padding + 16;
            let [high, low] = u16::try_from(length).unwrap().to_be_bytes();
            let header = [23, 3, 3, high, low];
            let mut record = header.to_vec();
            record.extend_from_slice(data);
            record.push(u8::from(content));
            record.resize(record.len() + padding, 0);
            let mut nonce = self.iv;
            for (byte, value) in nonce[4..].iter_mut().zip(self.sequence.to_be_bytes()) {
                *byte ^= value;
            }
            self.sequence += 1;
            let tag = self
                .cipher
                .encrypt_inout_detached((&nonce).into(), &header, (&mut record[5..]).into())
                .unwrap();
            record.extend_from_slice(&tag);
            record
        }
    }

    #[test]
    fn write_after_buffered_tls_records_keeps_their_plaintext() {
        task::block_on(async {
            let (authority, server) = memory_fixture();
            let mut session = memory_session(&server, authority).await;
            // Queue separate TLS records for the same transport read.
            server.send(b"first");
            server.send(b"second");

            let mut received = [0; 16];
            assert_eq!(session.read(&mut received[..1]).await, Ok(1));
            assert_eq!(&received[..1], b"f");
            // The second record is already received. The write keeps its plaintext.
            assert_eq!(session.write(b"reply").await, Ok(5));
            session.flush().await.unwrap();
            session.assert_consistent();
            let mut count = 0;
            while count < 10 {
                count += session.read(&mut received[count..]).await.unwrap();
            }
            assert_eq!(&received[..count], b"irstsecond");
            server.expect(b"reply");
        });
    }

    #[test]
    fn writes_continue_while_the_buffer_is_full_of_unread_records() {
        let small = [1; 1000];
        let maximum = [16 * 1024; 3];
        let mixed = [5000, 1, 16 * 1024, 300, 7000, 2];
        for (lengths, read_length, update_keys) in [
            (&small[..], 7, false),
            (&maximum, 1000, false),
            (&mixed, 4096, true),
        ] {
            task::block_on(async {
                let (authority, server) = memory_fixture();
                let mut session = memory_session(&server, authority).await;
                let mut sent = vec![];
                for (index, &length) in lengths.iter().enumerate() {
                    let start = sent.len();
                    sent.extend((0..length).map(|byte| (byte * 7 + index) as u8));
                    server.send(&sent[start..]);
                    if update_keys {
                        let mut connection = server.connection.borrow_mut();
                        connection.refresh_traffic_keys().unwrap();
                    }
                }

                let mut received = vec![];
                let mut buffer = vec![0; read_length];
                while received.len() < sent.len() {
                    let count = session.read(&mut buffer).await.unwrap();
                    assert_ne!(count, 0);
                    session.assert_consistent();
                    received.extend_from_slice(&buffer[..count]);
                    // The first write processes the records in the buffer. The second
                    // one finds unread plaintext and at most a part of a record.
                    for reply in [b"one", b"two"] {
                        assert_eq!(session.write(reply).await, Ok(3));
                        session.assert_consistent();
                    }
                    session.flush().await.unwrap();
                    server.expect(b"onetwo");
                }
                assert_eq!(received, sent);
            });
        }
    }

    #[test]
    fn a_cancelled_read_or_write_keeps_the_unread_plaintext() {
        task::block_on(async {
            let (authority, server) = memory_fixture();
            let mut session = memory_session(&server, authority).await;
            let sent: Vec<u8> = (0..300).map(|byte| byte as u8).collect();
            server.send(&sent);
            server.send(b"next");

            // Cancel reads in the header and in the body of the record.
            let mut received = [0; 304];
            for budget in [3, 100, 200] {
                server.budget.set(budget);
                let read = embassy_futures::poll_once(session.read(&mut received[..10]));
                assert!(read.is_pending());
                session.assert_consistent();
            }
            server.budget.set(usize::MAX);
            assert_eq!(session.read(&mut received[..10]).await, Ok(10));

            server.budget.set(0);
            let write = embassy_futures::poll_once(session.write(b"one"));
            assert_eq!(write, core::task::Poll::Ready(Ok(3)));
            assert!(embassy_futures::poll_once(session.write(b"two")).is_pending());
            session.assert_consistent();
            // The plaintext is in the buffer, so a read does not need the socket.
            let read = embassy_futures::poll_once(session.read(&mut received[10..20]));
            assert_eq!(read, core::task::Poll::Ready(Ok(10)));

            server.budget.set(usize::MAX);
            assert_eq!(session.write(b"two").await, Ok(3));
            session.flush().await.unwrap();
            server.expect(b"onetwo");
            let mut count = 20;
            while count < received.len() {
                count += session.read(&mut received[count..]).await.unwrap();
            }
            assert_eq!(received[..300], sent);
            assert_eq!(&received[300..], b"next");
        });
    }

    #[test]
    fn a_cancelled_write_does_not_repeat_or_lose_bytes() {
        task::block_on(async {
            let (authority, server) = memory_fixture();
            let mut session = memory_session(&server, authority).await;

            // The socket accepts nothing. The first write only encrypts its bytes.
            server.budget.set(0);
            assert_eq!(
                embassy_futures::poll_once(session.write(b"one")),
                core::task::Poll::Ready(Ok(3))
            );
            // The second write waits to send the first record. Cancel it.
            assert!(embassy_futures::poll_once(session.write(b"two")).is_pending());
            server.budget.set(usize::MAX);
            assert_eq!(session.write(b"two").await, Ok(3));
            session.flush().await.unwrap();
            server.expect(b"onetwo");
            let mut reader = server.connection.borrow_mut();
            assert!(reader.reader().read(&mut [0; 1]).is_err());
        });
    }

    #[test]
    fn a_close_by_the_peer_keeps_the_unread_plaintext() {
        task::block_on(async {
            let (authority, server) = memory_fixture();
            let mut session = memory_session(&server, authority).await;
            server.send(b"first");
            server.send(b"second");
            server.connection.borrow_mut().send_close_notify();

            let mut received = [0; 11];
            assert_eq!(session.read(&mut received[..1]).await, Ok(1));
            assert_eq!(session.write(b"reply").await, Err(Kind::ConnectionAborted));
            session.assert_consistent();
            let mut count = 1;
            while count < received.len() {
                count += session.read(&mut received[count..]).await.unwrap();
            }
            assert_eq!(&received, b"firstsecond");
            // The close is not a failure: the client can still write.
            for _ in 0..2 {
                assert_eq!(session.read(&mut received).await, Ok(0));
                session.assert_consistent();
                assert_eq!(session.write(b"reply").await, Ok(5));
            }
            session.flush().await.unwrap();
            server.expect(b"replyreply");
        });
    }

    #[test]
    fn reads_records_with_padding_and_without_data() {
        // The length of the data and of the padding of each record.
        let small = [(5, 0), (0, 0), (0, 200), (3, 255), (0, 1), (4, 0)];
        let large = [(1, 16 * 1024 - 1), (0, 16 * 1024), (16 * 1024, 0), (4, 9)];
        for (lengths, write) in [(&small[..], true), (&small, false), (&large, false)] {
            task::block_on(async {
                let (authority, server) = memory_fixture();
                let mut session = memory_session(&server, authority).await;
                let mut sealer = Sealer::take(&server);
                let mut sent = vec![];
                for &(length, padding) in lengths {
                    let start = sent.len();
                    sent.extend((0..length).map(|byte| (byte * 7 + start) as u8));
                    server.records.borrow_mut().extend(sealer.seal(
                        ContentType::ApplicationData,
                        &sent[start..],
                        padding,
                    ));
                }

                let mut received = vec![0; sent.len()];
                let mut count = session.read(&mut received[..1]).await.unwrap();
                if write {
                    assert_eq!(session.write(b"reply").await, Ok(5));
                }
                while count < sent.len() {
                    session.assert_consistent();
                    let end = received.len().min(count + 1000);
                    count += session.read(&mut received[count..end]).await.unwrap();
                }
                session.assert_consistent();
                assert_eq!(received, sent);
            });
        }
    }

    #[test]
    fn joins_fragmented_session_tickets_behind_unread_plaintext() {
        // A NewSessionTicket message with a ticket of three bytes.
        const TICKET: [u8; 21] = [
            4, 0, 0, 17, 0, 0, 1, 0, 1, 2, 3, 4, 1, 9, 0, 3, 7, 7, 7, 0, 0,
        ];
        let sent: Vec<u8> = (0..60).collect();
        // Stop the first reception at different positions of the records.
        for cut in (1..270).step_by(13) {
            task::block_on(async {
                let (authority, server) = memory_fixture();
                let mut session = memory_session(&server, authority).await;
                let mut sealer = Sealer::take(&server);
                let mut records = vec![];
                for (content, data) in [
                    (ContentType::ApplicationData, &sent[..30]),
                    (ContentType::Handshake, &TICKET[..2]),
                    (ContentType::Handshake, &TICKET[2..9]),
                    (ContentType::Handshake, &TICKET[9..]),
                    (ContentType::ApplicationData, &sent[30..50]),
                    (ContentType::Handshake, [TICKET; 2].as_flattened()),
                    (ContentType::ApplicationData, &sent[50..]),
                ] {
                    records.extend(sealer.seal(content, data, 0));
                }
                assert!(cut < records.len());
                server.records.replace(records);

                server.budget.set(cut);
                let mut received = vec![];
                let mut buffer = [0; 7];
                if let core::task::Poll::Ready(count) =
                    embassy_futures::poll_once(session.read(&mut buffer[..1]))
                {
                    received.extend_from_slice(&buffer[..count.unwrap()]);
                }
                // The write processes each complete record, also a part of a ticket.
                assert_eq!(session.write(b"reply").await, Ok(5));
                server.budget.set(usize::MAX);
                while received.len() < sent.len() {
                    let count = session.read(&mut buffer).await.unwrap();
                    received.extend_from_slice(&buffer[..count]);
                    assert_eq!(session.write(b"reply").await, Ok(5));
                }
                assert_eq!(received, sent, "cut {cut}");
            });
        }
    }

    #[test]
    fn a_bad_record_fails_each_operation_after_the_unread_plaintext() {
        task::block_on(async {
            let (authority, server) = memory_fixture();
            let mut session = memory_session(&server, authority).await;
            let mut sealer = Sealer::take(&server);
            let mut records = sealer.seal(ContentType::ApplicationData, b"first", 0);
            records.extend(sealer.seal(ContentType::ApplicationData, b"second", 0));
            *records.last_mut().unwrap() ^= 1;
            server.records.replace(records);

            let mut received = [0; 16];
            assert_eq!(session.read(&mut received[..1]).await, Ok(1));
            assert_eq!(session.write(b"reply").await, Err(Kind::ProtocolError));
            assert_eq!(session.read(&mut received[1..]).await, Ok(4));
            assert_eq!(&received[..5], b"first");
            for _ in 0..2 {
                let error = Err(Kind::ProtocolError);
                assert_eq!(session.read(&mut received).await, error);
                assert_eq!(session.write(b"reply").await, error);
            }
        });
    }

    #[test]
    fn a_plaintext_handshake_record_fails_each_later_operation() {
        task::block_on(async {
            let (authority, server) = memory_fixture();
            let mut session = memory_session(&server, authority).await;
            let mut sealer = Sealer::take(&server);
            let mut records = sealer.seal(ContentType::ApplicationData, b"first", 0);
            // A ClientHello message without encryption, in the same reception.
            records.extend([22, 3, 3, 0, 4, 1, 0, 0, 0]);
            server.records.replace(records);

            for _ in 0..2 {
                let error = Err(Kind::ProtocolError);
                assert_eq!(session.read(&mut [0; 16]).await, error);
                assert_eq!(session.write(b"reply").await, error);
            }
        });
    }

    #[test]
    fn a_partial_read_allocates_only_the_record_of_rustls() {
        use testing_support::MemoryManager;

        task::block_on(async {
            let (authority, server) = memory_fixture();
            let mut session = memory_session(&server, authority).await;
            server.send(&[37; 16 * 1024]);
            let mut records = vec![];
            server
                .connection
                .borrow_mut()
                .write_tls(&mut records)
                .unwrap();
            server.records.replace(records);

            MemoryManager::reset_thread_peak();
            assert_eq!(session.read(&mut [0; 99]).await, Ok(99));
            assert!(MemoryManager::thread_peak_bytes() < 16 * 1024 + 512);
            assert!(MemoryManager::thread_live_bytes() < 512);
        });
    }

    #[task::test]
    async fn keeps_data_that_arrives_with_the_server_handshake() {
        let manager = crate::tests::initialize().await;
        let trusted = TrustedServer::install(manager).await;
        let mut configuration = (*trusted.configuration).clone();
        configuration.send_half_rtt_data = true;
        let server = MemoryServer::new(Arc::new(configuration));
        // The server sends these records after its Finished message.
        server.send(b"first");
        server.send(b"second");

        let name = ServerName::try_from("localhost").unwrap();
        let mut session = trusted
            .service
            .open(MemorySocket(&server), name)
            .await
            .unwrap();
        session.assert_consistent();
        assert!(!server.connection.borrow().is_handshaking());
        let mut received = [0; 11];
        let mut count = 0;
        while count < received.len() {
            let end = received.len().min(count + 3);
            count += session.read(&mut received[count..end]).await.unwrap();
            session.assert_consistent();
        }
        assert_eq!(&received, b"firstsecond");
        assert_eq!(session.write(b"reply").await, Ok(5));
        session.flush().await.unwrap();
        server.expect(b"reply");
        drop(session);
        trusted.remove(manager).await;
    }

    const ROOT_TASK: task::TaskIdentifier = task::Manager::ROOT_TASK_IDENTIFIER;

    fn bucket_path(hash: &[u8; 32]) -> alloc::string::String {
        format!(
            "{}/{}",
            anchors::DIRECTORY,
            core::str::from_utf8(&anchors::bucket_name(hash)).unwrap()
        )
    }

    async fn write_bucket(
        file_system: &virtual_file_system::VirtualFileSystem,
        anchor: &TrustAnchor<'_>,
        key: &SigningKey,
        signed: bool,
    ) -> [u8; 32] {
        let hash: [u8; 32] = Sha256::digest(&anchor.subject).into();
        let path = bucket_path(&hash);
        let mut message = anchors::DOMAIN.to_vec();
        for field in [
            anchor.subject.as_ref(),
            anchor.subject_public_key_info.as_ref(),
            anchor.name_constraints.as_deref().unwrap_or_default(),
        ] {
            message.extend_from_slice(&u16::try_from(field.len()).unwrap().to_be_bytes());
            message.extend_from_slice(field);
        }
        let signature = if signed {
            key.sign(&message).to_bytes()
        } else {
            [0; 64]
        };
        let mut file = File::open(
            file_system,
            ROOT_TASK,
            Path::from_str(&path),
            file_system::Flags::new(
                file_system::AccessFlags::Write,
                Some(file_system::CreateFlags::CREATE_TRUNCATE),
                None,
            ),
        )
        .await
        .unwrap();
        assert_eq!(file.write(&signature).await.unwrap(), signature.len());
        assert_eq!(file.write(&message).await.unwrap(), message.len());
        file.set_permissions(file_system::Permissions::from_octal(0o644).unwrap())
            .await
            .unwrap();
        file.close(file_system).await.unwrap();
        hash
    }

    /// The server end of a connection on the loopback link.
    struct Peer {
        socket: TcpSocket,
        server: ServerConnection,
    }

    impl Peer {
        /// Connect the service to a new server on `port`.
        async fn connect(server: &TrustedServer, port: u16) -> (super::super::Connection, Self) {
            let manager = crate::tests::initialize().await;
            let socket = manager.new_tcp_socket(1024, 1024, None).await.unwrap();
            socket
                .with_mutable(|socket| socket.listen(port).unwrap())
                .await;
            let mut peer = Self {
                socket,
                server: ServerConnection::new(server.configuration.clone()).unwrap(),
            };
            let accept = async {
                peer.socket
                    .accept(Some([127, 0, 0, 1]), crate::Port::from_inner(port))
                    .await
                    .unwrap();
                while peer.server.is_handshaking() {
                    peer.send().await;
                    assert!(matches!(peer.receive().await, Ok(true)));
                }
            };
            let connect = server
                .service
                .connect("127.0.0.1", port, Duration::from_secs(10));
            let (connection, ()) = embassy_futures::join::join(connect, accept).await;
            (connection.unwrap(), peer)
        }

        async fn send(&mut self) {
            while self.server.wants_write() {
                let mut records = Vec::new();
                self.server.write_tls(&mut records).unwrap();
                let mut records = &records[..];
                while !records.is_empty() {
                    records = &records[self.socket.write(records).await.unwrap()..];
                }
            }
        }

        /// Receive records. Return `false` at the end of the stream.
        async fn receive(&mut self) -> Result<bool> {
            let mut records = [0; 512];
            let count = self.socket.read(&mut records).await?;
            let mut records = &records[..count];
            while !records.is_empty() {
                self.server.read_tls(&mut records).unwrap();
                self.server.process_new_packets().unwrap();
            }
            Ok(count != 0)
        }

        /// Receive until the client closed, and check that `close_notify` came first.
        async fn expect_close(&mut self, data: &[u8]) {
            while self.receive().await.unwrap() {}
            let mut received = vec![];
            // Without `close_notify`, the reader reports an error at the end.
            self.server.reader().read_to_end(&mut received).unwrap();
            assert_eq!(received, data);
        }
    }

    /// Fail when the only slot of `service` does not become free soon. A socket that
    /// the stack keeps holds it for 15 seconds.
    async fn expect_free_slot(service: &'static Service) {
        embassy_time::with_timeout(embassy_time::Duration::from_secs(1), service.acquire_slot())
            .await
            .expect("the connection keeps its slot")
            .unwrap();
    }

    /// Read `socket` until the connection ends. A closed connection gives `Ok(0)`, and an
    /// aborted connection gives an error.
    async fn end_of(socket: &mut TcpSocket) -> Result<usize> {
        let mut bytes = [0; 512];
        loop {
            match socket.read(&mut bytes).await {
                Ok(count) if count > 0 => {}
                end => return end,
            }
        }
    }

    enum Failure {
        RefusedCertificate,
        TimeLimit,
        CancelledCaller,
    }

    /// The server keeps its end open. A socket that the client closes and does not abort
    /// then holds its slot for 15 seconds.
    #[task::test]
    async fn a_failed_connection_frees_its_slot_without_a_warning() {
        let manager = crate::tests::initialize().await;
        let server = TrustedServer::install(manager).await;
        let service = server.service;
        let mut warnings = testing_support::logger::warning_count();

        // Nothing listens on this port, so the TCP connection fails.
        let refused = service.connect("127.0.0.1", 51270, Duration::from_secs(5));
        assert!(refused.await.is_err());
        expect_free_slot(service).await;
        assert_eq!(testing_support::logger::warning_count(), warnings);

        for (port, failure) in [
            (51271, Failure::RefusedCertificate),
            (51272, Failure::TimeLimit),
            (51273, Failure::CancelledCaller),
        ] {
            let mut socket = manager.new_tcp_socket(1024, 1024, None).await.unwrap();
            socket
                .with_mutable(|socket| socket.listen(port).unwrap())
                .await;
            let port_number = crate::Port::from_inner(port);
            let end = match failure {
                // The certificate of the server does not name this address.
                Failure::RefusedCertificate => {
                    let connect = service.connect("127.0.0.2", port, Duration::from_secs(5));
                    let serve = async {
                        let address = None::<crate::IpAddress>;
                        socket.accept(address, port_number).await.unwrap();
                        let mut peer = Peer {
                            socket,
                            server: ServerConnection::new(server.configuration.clone()).unwrap(),
                        };
                        loop {
                            peer.send().await;
                            match peer.receive().await {
                                Ok(true) => {}
                                end => return (peer.socket, end.map(usize::from)),
                            }
                        }
                    };
                    let (connection, end) = embassy_futures::join::join(connect, serve).await;
                    assert!(connection.is_err());
                    end
                }
                // The server does not answer.
                Failure::TimeLimit => {
                    let connect = service.connect("127.0.0.1", port, Duration::from_secs(1));
                    let accept = socket.accept(None::<crate::IpAddress>, port_number);
                    let (connection, accepted) = embassy_futures::join::join(connect, accept).await;
                    accepted.unwrap();
                    assert!(matches!(connection, Err(Kind::TimedOut)));
                    let end = end_of(&mut socket).await;
                    (socket, end)
                }
                Failure::CancelledCaller => {
                    let connect = service.connect("127.0.0.1", port, Duration::from_secs(30));
                    let cancel = async {
                        let address = None::<crate::IpAddress>;
                        socket.accept(address, port_number).await.unwrap();
                        task::sleep(Duration::from_millis(100)).await;
                    };
                    // `select` drops both futures, and thus the connection attempt.
                    let outcome = embassy_futures::select::select(connect, cancel).await;
                    assert!(matches!(
                        outcome,
                        embassy_futures::select::Either::Second(())
                    ));
                    drop(outcome);
                    let end = end_of(&mut socket).await;
                    (socket, end)
                }
            };
            let (mut socket, end) = end;
            assert!(end.is_err(), "the client did not abort: {end:?}");
            expect_free_slot(service).await;
            // TLS reports the refused certificate. The socket adds no warning.
            warnings += usize::from(matches!(failure, Failure::RefusedCertificate));
            assert_eq!(testing_support::logger::warning_count(), warnings);
            socket.close_forced().await;
        }
        server.remove(manager).await;
    }

    /// The service aborts the socket only while the connection opens.
    #[task::test]
    async fn a_dropped_connection_closes_with_a_warning() {
        let manager = crate::tests::initialize().await;
        let server = TrustedServer::install(manager).await;
        let (connection, mut peer) = Peer::connect(&server, 51281).await;
        let warnings = testing_support::logger::warning_count();
        drop(connection);
        assert_eq!(testing_support::logger::warning_count(), warnings + 1);
        assert_eq!(end_of(&mut peer.socket).await, Ok(0));
        peer.socket.close().await;
        expect_free_slot(server.service).await;
        server.remove(manager).await;
    }

    #[task::test]
    async fn close_sends_the_waiting_data_and_close_notify() {
        let manager = crate::tests::initialize().await;
        let server = TrustedServer::install(manager).await;
        let (mut connection, mut peer) = Peer::connect(&server, 51240).await;
        // The record waits in the session.
        assert_eq!(
            embedded_io_async::Write::write(&mut connection, b"last").await,
            Ok(4)
        );
        // The server does not answer at the TLS level. The close does not wait for it.
        let started = std::time::Instant::now();
        connection.close().await;
        assert!(started.elapsed() < Duration::from_secs(1));
        drop(connection);
        peer.expect_close(b"last").await;
        peer.socket.close().await;
        expect_free_slot(server.service).await;
        server.remove(manager).await;
    }

    #[task::test]
    async fn close_after_the_server_closed_sends_close_notify() {
        let manager = crate::tests::initialize().await;
        let server = TrustedServer::install(manager).await;
        let (mut connection, mut peer) = Peer::connect(&server, 51241).await;
        peer.server.send_close_notify();
        peer.send().await;
        peer.socket.close().await;
        // The client gets the close of the server and does not read it.
        task::sleep(Duration::from_millis(50)).await;
        connection.close().await;
        drop(connection);
        peer.expect_close(b"").await;
        expect_free_slot(server.service).await;
        server.remove(manager).await;
    }

    #[task::test]
    async fn close_aborts_when_the_server_takes_no_more_bytes() {
        let manager = crate::tests::initialize().await;
        let server = TrustedServer::install(manager).await;
        let (mut connection, mut peer) = Peer::connect(&server, 51242).await;
        // The server reads nothing, so its window fills and bytes stay in the client.
        for _ in 0..2 {
            assert_eq!(
                embedded_io_async::Write::write(&mut connection, &[0; 2000]).await,
                Ok(2000)
            );
        }
        let started = std::time::Instant::now();
        connection.close().await;
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_secs(2), "{elapsed:?}");
        assert!(elapsed < Duration::from_secs(4), "{elapsed:?}");
        drop(connection);
        // The abort frees the client while the server still takes no byte.
        expect_free_slot(server.service).await;
        let mut bytes = [0; 512];
        let end = loop {
            match peer.socket.read(&mut bytes).await {
                Ok(0) => break Ok(()),
                Ok(_) => {}
                Err(error) => break Err(error),
            }
        };
        assert_eq!(end, Err(Kind::ConnectionReset));
        peer.socket.close().await;
        server.remove(manager).await;
    }

    async fn exchange(service: &Service, fixture: &Fixture, name: &str) -> Result<()> {
        let (stream, server) = fixture.start();
        let result = async {
            let mut session = service
                .open(stream, ServerName::try_from(name).unwrap().to_owned())
                .await?;
            assert_eq!(session.write(b"GET / HTTP/1.0\r\n\r\n").await?, 18);
            let mut data = vec![0; 16 * 1024 + 19];
            let mut offset = 0;
            while offset < data.len() {
                let end = (offset + 99).min(data.len());
                let count = session.read(&mut data[offset..end]).await?;
                assert_ne!(count, 0);
                offset += count;
            }
            assert_eq!(&data[..19], b"HTTP/1.0 200 OK\r\n\r\n");
            assert!(data[19..].iter().all(|&byte| byte == 37));
            assert_eq!(session.read(&mut [0u8; 1]).await?, 0);
            Ok(())
        }
        .await;
        server.join().unwrap();
        // `HostSocket` never waits, so the poll limit applies to each connection.
        task::yield_now().await;
        result
    }

    #[task::test]
    async fn retired_socket_keeps_its_tls_slot_until_reaped() {
        use smoltcp::socket::tcp::{Socket as Tcp, SocketBuffer};

        static SLOTS: Slots = Slots::new(1);
        let manager = crate::tests::initialize().await;
        let stack = manager.stacks.read().await[0].clone();
        let slot = SLOTS.try_acquire(1).unwrap();
        stack
            .with_mutable(|stack| {
                let mut socket = Tcp::new(
                    SocketBuffer::new(vec![0; SOCKET_CAPACITY]),
                    SocketBuffer::new(vec![0; SOCKET_CAPACITY]),
                );
                socket.listen(4567).unwrap();
                let handle = stack.add_socket(socket);

                stack.retire_socket(handle, Some(slot));
                stack.reap_retired_sockets();
                assert!(SLOTS.try_acquire(1).is_none());

                stack.sockets.get_mut::<Tcp>(handle).abort();
                stack.reap_retired_sockets();
                assert!(!stack.sockets.iter().any(|(socket, _)| socket == handle));
                assert!(SLOTS.try_acquire(1).is_some());
            })
            .await;
    }

    #[test]
    fn reads_the_start_of_the_validity_period() {
        // The years before 2050 use the ASN.1 type `UTCTime`, the later ones
        // `GeneralizedTime`.
        for (year, seconds) in [(2026, 1_767_225_600), (2060, 2_840_140_800)] {
            let mut parameters = CertificateParams::default();
            parameters.not_before = rcgen::date_time_ymd(year, 1, 1);
            let signed = parameters
                .self_signed(&KeyPair::generate().unwrap())
                .unwrap();
            let der = signed.der();
            let leaf = webpki::EndEntityCert::try_from(der).unwrap();
            assert_eq!(certificate::not_before(&leaf), Some(seconds));
        }
    }

    #[task::test]
    async fn a_verified_certificate_limits_the_time_after_a_restart() {
        /// The start of the validity period that `rcgen` writes by default.
        const NOT_BEFORE: u64 = 157_766_400;
        const DAY: u64 = 86_400;
        /// 1 January 2100.
        const FUTURE: u64 = 4_102_444_800;

        async fn stored(file_system: &virtual_file_system::VirtualFileSystem) -> Option<String> {
            read_text(file_system, ROOT_TASK, minimum_time::PATH, 20)
                .await
                .unwrap()
        }

        let manager = crate::tests::initialize().await;
        let server = TrustedServer::install(manager).await;
        let file_system = manager.tls_file_system();
        let clock = server.service.clock.manager;
        let fixture = Fixture {
            authority: CertificateDer::from(vec![]),
            connection: server.configuration.clone(),
        };
        let start = || {
            let key = SigningKey::from_bytes(&[33; 32]).verifying_key();
            let policy = TrustPolicy::new(key.to_bytes(), None).unwrap();
            Service::new(manager, clock, policy, NonZeroUsize::MIN).unwrap()
        };

        // A false time in the future does not become the limit, and the same
        // service works after the correction of the clock.
        set_clock(clock, time::ClockSource::Network, FUTURE);
        let service = start();
        exchange(&service, &fixture, "localhost").await.unwrap();
        set_clock(clock, time::ClockSource::Network, NOT_BEFORE + DAY);
        exchange(&service, &fixture, "localhost").await.unwrap();
        assert_eq!(stored(file_system).await, Some(NOT_BEFORE.to_string()));

        // After a restart, TLS refuses a network time before the limit.
        set_clock(clock, time::ClockSource::Network, NOT_BEFORE - DAY);
        assert_eq!(
            exchange(&start(), &fixture, "localhost").await,
            Err(Kind::InvalidState)
        );
        set_clock(clock, time::ClockSource::Network, NOT_BEFORE + DAY);
        exchange(&start(), &fixture, "localhost").await.unwrap();

        // An increase of less than one day does not cause a write.
        let service = start();
        exchange(&service, &fixture, "localhost").await.unwrap();
        service
            .minimum_time
            .store(file_system, NOT_BEFORE + DAY - 1)
            .await;
        assert_eq!(stored(file_system).await, Some(NOT_BEFORE.to_string()));
        service
            .minimum_time
            .store(file_system, NOT_BEFORE + DAY)
            .await;
        assert_eq!(
            stored(file_system).await,
            Some((NOT_BEFORE + DAY).to_string())
        );

        // A stored limit in the future refuses the correct time.
        replace_text(
            file_system,
            ROOT_TASK,
            minimum_time::PATH,
            &FUTURE.to_string(),
        )
        .await
        .unwrap();
        assert_eq!(
            exchange(&start(), &fixture, "localhost").await,
            Err(Kind::InvalidState)
        );

        // A damaged file does not stop TLS.
        replace_text(file_system, ROOT_TASK, minimum_time::PATH, "damaged")
            .await
            .unwrap();
        exchange(&start(), &fixture, "localhost").await.unwrap();

        server.remove(manager).await;
    }

    #[task::test]
    async fn authenticates_before_exposing_local_tls_connections() {
        let manager = crate::tests::initialize().await;
        let _trust_store = TRUST_STORE.lock().await;
        let file_system = manager.tls_file_system();
        let signing_key = SigningKey::from_bytes(&[33; 32]);
        let policy = TrustPolicy::new(signing_key.verifying_key().to_bytes(), None).unwrap();
        let clock = crate::sntp::support::host_time_manager();
        set_clock(
            clock,
            time::ClockSource::Network,
            u64::try_from(clock.realtime_now().unwrap().as_nanos() / 1_000_000_000).unwrap(),
        );
        let service = &Service::new(manager, clock, policy, NonZeroUsize::MIN).unwrap();
        let fixture = Fixture::new(
            KeyPair::generate().unwrap(),
            KeyPair::generate().unwrap(),
            true,
            false,
        );
        let anchor = webpki::anchor_from_trusted_cert(&fixture.authority).unwrap();
        assert_eq!(
            exchange(service, &fixture, "localhost").await,
            Err(Kind::PermissionDenied)
        );

        #[cfg(feature = "transport_layer_security_recovery")]
        let recovery_service = {
            let policy = TrustPolicy::new(signing_key.verifying_key().to_bytes(), None)
                .unwrap()
                .with_recovery(alloc::boxed::Box::leak(alloc::boxed::Box::new([
                    anchor.to_owned()
                ])));
            let service = Service::new(manager, clock, policy, NonZeroUsize::MIN).unwrap();
            exchange(&service, &fixture, "localhost").await.unwrap();
            service
        };

        for path in ["/system/trust", anchors::DIRECTORY] {
            file_system
                .create_directory(ROOT_TASK, &Path::from_str(path))
                .await
                .unwrap();
            file_system
                .set_permissions(
                    ROOT_TASK,
                    Path::from_str(path),
                    file_system::Permissions::from_octal(0o755).unwrap(),
                )
                .await
                .unwrap();
        }
        #[cfg(feature = "transport_layer_security_recovery")]
        assert_eq!(
            exchange(&recovery_service, &fixture, "localhost").await,
            Err(Kind::PermissionDenied)
        );

        write_bucket(file_system, &anchor, &signing_key, false).await;
        assert_eq!(
            exchange(service, &fixture, "localhost").await,
            Err(Kind::PermissionDenied)
        );

        let hash = write_bucket(file_system, &anchor, &signing_key, true).await;
        let permissions = file_system::Permissions::from_octal(0o644).unwrap();
        let path = bucket_path(&hash);
        file_system
            .set_permissions(
                ROOT_TASK,
                Path::from_str(&path),
                permissions.set_others(file_system::Permission::READ_WRITE),
            )
            .await
            .unwrap();
        assert_eq!(
            exchange(service, &fixture, "localhost").await,
            Err(Kind::PermissionDenied)
        );
        file_system
            .set_permissions(ROOT_TASK, Path::from_str(&path), permissions)
            .await
            .unwrap();

        exchange(service, &fixture, "localhost").await.unwrap();
        assert_eq!(
            exchange(service, &fixture, "different.example").await,
            Err(Kind::PermissionDenied)
        );
        let unknown = Fixture::new(
            KeyPair::generate().unwrap(),
            KeyPair::generate().unwrap(),
            false,
            false,
        );
        assert_eq!(
            exchange(service, &unknown, "localhost").await,
            Err(Kind::PermissionDenied)
        );

        let expired = Fixture::new(
            KeyPair::generate().unwrap(),
            KeyPair::generate().unwrap(),
            false,
            true,
        );
        let anchor = webpki::anchor_from_trusted_cert(&expired.authority).unwrap();
        write_bucket(file_system, &anchor, &signing_key, true).await;
        assert_eq!(
            exchange(service, &expired, "localhost").await,
            Err(Kind::PermissionDenied)
        );

        for (leaf_usage, intermediate_usage) in [
            (
                vec![KeyUsagePurpose::KeyEncipherment],
                KeyUsagePurpose::KeyCertSign,
            ),
            (
                vec![KeyUsagePurpose::DigitalSignature],
                KeyUsagePurpose::CrlSign,
            ),
        ] {
            let fixture = Fixture::with_key_usage(
                KeyPair::generate().unwrap(),
                KeyPair::generate().unwrap(),
                false,
                false,
                leaf_usage,
                intermediate_usage,
                Chain::Standard,
            );
            let anchor = webpki::anchor_from_trusted_cert(&fixture.authority).unwrap();
            write_bucket(file_system, &anchor, &signing_key, true).await;
            assert_eq!(
                exchange(service, &fixture, "localhost").await,
                Err(Kind::PermissionDenied)
            );
        }

        for (chain, expected) in [
            (Chain::Padded(MAXIMUM_CERTIFICATE_BYTES - 32), Ok(())),
            (
                Chain::Padded(MAXIMUM_CERTIFICATE_BYTES + 32),
                Err(Kind::ProtocolError),
            ),
            (Chain::TooManyCertificates, Err(Kind::ProtocolError)),
        ] {
            let fixture = Fixture::with_key_usage(
                KeyPair::generate().unwrap(),
                KeyPair::generate().unwrap(),
                true,
                false,
                vec![],
                KeyUsagePurpose::KeyCertSign,
                chain,
            );
            let anchor = webpki::anchor_from_trusted_cert(&fixture.authority).unwrap();
            write_bucket(file_system, &anchor, &signing_key, true).await;
            assert_eq!(exchange(service, &fixture, "localhost").await, expected);
        }

        let der = rsa_key();
        let key = || KeyPair::try_from(&PrivatePkcs8KeyDer::from(der.as_slice())).unwrap();
        let fixture = Fixture::new(key(), key(), false, false);
        let anchor = webpki::anchor_from_trusted_cert(&fixture.authority).unwrap();
        write_bucket(file_system, &anchor, &signing_key, true).await;
        exchange(service, &fixture, "localhost").await.unwrap();

        let key = || KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).unwrap();
        let fixture = Fixture::new(key(), key(), false, false);
        let anchor = webpki::anchor_from_trusted_cert(&fixture.authority).unwrap();
        write_bucket(file_system, &anchor, &signing_key, true).await;
        exchange(service, &fixture, "localhost").await.unwrap();
    }

    /// Measure the client-thread heap peak for the scenarios in decision record 0338.
    ///
    /// The counts are the requested bytes of the allocations of this thread, which
    /// runs the client. The test server has its own thread. Run on a 32-bit target:
    /// `cargo test --locked -p xila-network --lib --target i686-unknown-linux-gnu \
    ///   --features transport_layer_security measure_tls_heap_peaks -- --ignored --nocapture`
    #[task::test]
    #[ignore = "prints TLS heap measurements for decision record 0338"]
    async fn measure_tls_heap_peaks() {
        use rsa::pkcs8::EncodePrivateKey;
        use testing_support::MemoryManager;

        let manager = crate::tests::initialize().await;
        let _trust_store = TRUST_STORE.lock().await;
        let file_system = manager.tls_file_system();
        let signing_key = SigningKey::from_bytes(&[33; 32]);
        let policy = TrustPolicy::new(signing_key.verifying_key().to_bytes(), None).unwrap();
        let clock = crate::sntp::support::host_time_manager();
        set_clock(
            clock,
            time::ClockSource::Network,
            u64::try_from(clock.realtime_now().unwrap().as_nanos() / 1_000_000_000).unwrap(),
        );
        let service = &Service::new(manager, clock, policy, NonZeroUsize::MIN).unwrap();
        for path in ["/system/trust", anchors::DIRECTORY] {
            match file_system
                .create_directory(ROOT_TASK, &Path::from_str(path))
                .await
            {
                Ok(()) | Err(Kind::AlreadyExists) => {}
                Err(error) => panic!("{error}"),
            }
            file_system
                .set_permissions(
                    ROOT_TASK,
                    Path::from_str(path),
                    file_system::Permissions::from_octal(0o755).unwrap(),
                )
                .await
                .unwrap();
        }

        let rsa = rsa::PrivateKey::new(&mut rand_core::UnwrapErr(getrandom::SysRng), 2048).unwrap();
        let der = rsa.to_pkcs8_der().unwrap();
        let rsa_key = || KeyPair::try_from(&PrivatePkcs8KeyDer::from(der.as_bytes())).unwrap();
        let ecdsa_key = || KeyPair::generate().unwrap();
        // `fragment` limits the records of the server to 512 bytes.
        let ecdsa = |fragment| Fixture::new(ecdsa_key(), ecdsa_key(), fragment, false);
        let fixtures = [
            // The first connection also writes the time limit file.
            ("first-connection", ecdsa(true)),
            ("ecdsa-512", ecdsa(true)),
            ("ecdsa-full", ecdsa(false)),
            (
                "ecdsa-12k",
                Fixture::with_key_usage(
                    ecdsa_key(),
                    ecdsa_key(),
                    true,
                    false,
                    vec![],
                    KeyUsagePurpose::KeyCertSign,
                    Chain::Padded(MAXIMUM_CERTIFICATE_BYTES - 32),
                ),
            ),
            // RSA root and leaf with an ECDSA intermediate, as in decision record 0338.
            (
                "rsa-mixed",
                Fixture::new(rsa_key(), rsa_key(), false, false),
            ),
            (
                "rsa-full",
                Fixture::with_key_usage(
                    rsa_key(),
                    rsa_key(),
                    false,
                    false,
                    vec![],
                    KeyUsagePurpose::KeyCertSign,
                    Chain::Intermediate(der.as_bytes().to_vec()),
                ),
            ),
        ];

        let mut data = vec![0u8; 16 * 1024 + 19];
        for (label, fixture) in fixtures {
            let anchor = webpki::anchor_from_trusted_cert(&fixture.authority).unwrap();
            let hash = write_bucket(file_system, &anchor, &signing_key, true).await;
            let anchor_len = file_system
                .get_link_statistics_for_task(ROOT_TASK, &Path::from_str(&bucket_path(&hash)))
                .await
                .unwrap()
                .size;
            let (stream, server) = fixture.start();
            MemoryManager::reset_thread_peak();
            let mut session = service
                .open(
                    stream,
                    ServerName::try_from("localhost").unwrap().to_owned(),
                )
                .await
                .unwrap();
            assert_eq!(session.write(b"GET / HTTP/1.0\r\n\r\n").await.unwrap(), 18);
            session.flush().await.unwrap();
            let handshake_peak = MemoryManager::thread_peak_bytes();
            let retained = MemoryManager::thread_live_bytes();

            MemoryManager::reset_thread_peak();
            let mut offset = 0;
            while offset < data.len() {
                let end = (offset + 99).min(data.len());
                let count = session.read(&mut data[offset..end]).await.unwrap();
                assert_ne!(count, 0);
                offset += count;
            }
            assert_eq!(&data[..19], b"HTTP/1.0 200 OK\r\n\r\n");
            assert!(data[19..].iter().all(|&byte| byte == 37));
            assert_eq!(session.read(&mut [0u8; 1]).await.unwrap(), 0);
            let additional_response_peak = MemoryManager::thread_peak_bytes();
            drop(session);
            server.join().unwrap();

            std::println!(
                "{label}: pointer_bytes={} anchor={anchor_len} retained={retained} \
                 handshake_peak={handshake_peak} additional_response_peak={additional_response_peak} \
                 total_response_peak={}",
                size_of::<usize>(),
                retained + additional_response_peak
            );
        }
    }
}
