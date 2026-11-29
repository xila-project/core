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

#[cfg(not(any(target_os = "none", target_family = "wasm")))]
mod native {
    use super::*;
    use alloc::{format, vec};
    use ed25519_dalek::{Signer, SigningKey};
    use file_system::Path;
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, KeyUsagePurpose};
    use rustls::{
        ServerConfig, ServerConnection, StreamOwned,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer, TrustAnchor},
    };
    use sha2::{Digest, Sha256};
    use std::{
        io::{Read as _, Write as _},
        net::{TcpListener, TcpStream},
        thread,
    };
    use virtual_file_system::File;

    struct Fixture {
        authority: CertificateDer<'static>,
        connection: Arc<ServerConfig>,
    }

    impl Fixture {
        fn new(key: KeyPair, leaf_key: KeyPair, fragment: bool, expired: bool) -> Self {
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
            intermediate.key_usages = vec![KeyUsagePurpose::KeyCertSign];
            let key = KeyPair::generate().unwrap();
            let intermediate_certificate = intermediate.signed_by(&key, &issuer).unwrap();
            let issuer = Issuer::new(intermediate, key);

            let mut leaf = CertificateParams::new(["localhost".into()]).unwrap();
            leaf.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
            if expired {
                leaf.not_after = rcgen::date_time_ymd(2020, 1, 1);
            }
            let leaf = leaf.signed_by(&leaf_key, &issuer).unwrap();
            let mut connection = ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.der().clone(), intermediate_certificate.der().clone()],
                PrivatePkcs8KeyDer::from(leaf_key.serialize_der()).into(),
            )
            .unwrap();
            connection.max_fragment_size = fragment.then_some(512);
            connection.send_tls13_tickets = 0;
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
        result
    }

    #[task::test]
    async fn authenticates_before_exposing_local_tls_connections() {
        let manager = crate::tests::initialize().await;
        let file_system = manager.tls_file_system();
        let signing_key = SigningKey::from_bytes(&[33; 32]);
        let policy = TrustPolicy::new(signing_key.verifying_key().to_bytes(), None).unwrap();
        let service = manager.configure_tls(policy, NonZeroUsize::MIN).unwrap();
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
            let clock = crate::sntp::support::host_time_manager();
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

        use rsa::pkcs8::EncodePrivateKey;
        let rsa = rsa::RsaPrivateKey::new(&mut rand_core_06::OsRng, 2048).unwrap();
        let der = rsa.to_pkcs8_der().unwrap();
        let key = KeyPair::try_from(&PrivatePkcs8KeyDer::from(der.as_bytes())).unwrap();
        let leaf_key = KeyPair::try_from(&PrivatePkcs8KeyDer::from(der.as_bytes())).unwrap();
        let fixture = Fixture::new(key, leaf_key, false, false);
        let anchor = webpki::anchor_from_trusted_cert(&fixture.authority).unwrap();
        write_bucket(file_system, &anchor, &signing_key, true).await;
        exchange(service, &fixture, "localhost").await.unwrap();
    }
}
