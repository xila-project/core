use alloc::{sync::Arc, vec::Vec};
use core::{cell::RefCell, time::Duration};
use ed25519_dalek::VerifyingKey;
use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
use io_error::{Kind, Result};
use rustls::{
    CertificateError, DigitallySignedStruct, Error, PeerIncompatible, PeerMisbehaved,
    SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, TrustAnchor, UnixTime},
};
use sha2::{Digest, Sha256};
use virtual_file_system::VirtualFileSystem;
use webpki::{EndEntityCert, ExtendedKeyUsage, PathBuilder};

use super::{
    anchors,
    handshake::{MAXIMUM_CERTIFICATE_BYTES, MAXIMUM_CERTIFICATES},
    signatures,
};

struct Peer {
    end_entity: CertificateDer<'static>,
    intermediates: Vec<CertificateDer<'static>>,
    time: UnixTime,
}

pub(super) struct Verifier {
    peer: Mutex<CriticalSectionRawMutex, RefCell<Option<Peer>>>,
}

impl core::fmt::Debug for Verifier {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("Xila TLS certificate verifier")
    }
}

impl Verifier {
    pub(super) fn new() -> Self {
        Self {
            peer: Mutex::new(RefCell::new(None)),
        }
    }

    pub(super) fn has_peer(&self) -> bool {
        self.peer.lock(|peer| peer.borrow().is_some())
    }

    /// Verify the chain up to a trust anchor. Return the start of the validity
    /// period of the server certificate, in Unix seconds.
    pub(super) async fn authenticate(
        &self,
        file_system: &VirtualFileSystem,
        trust_key: &VerifyingKey,
        #[cfg(feature = "transport_layer_security_recovery")] recovery: &[TrustAnchor<'static>],
    ) -> Result<Option<u64>> {
        let peer = self
            .peer
            .lock(|peer| peer.borrow_mut().take())
            .ok_or(Kind::PermissionDenied)?;
        let leaf = EndEntityCert::try_from(&peer.end_entity).map_err(|_| Kind::PermissionDenied)?;
        if !anchors::store_exists(file_system).await? {
            #[cfg(feature = "transport_layer_security_recovery")]
            if !recovery.is_empty() && verify_path(&leaf, &peer, recovery) {
                return Ok(not_before(&leaf));
            }
            return Err(Kind::PermissionDenied);
        }
        let mut searched = [[0u8; 32]; MAXIMUM_CERTIFICATES];
        let mut searched_count = 0;
        for certificate in core::iter::once(&peer.end_entity).chain(&peer.intermediates) {
            let Ok(certificate) = EndEntityCert::try_from(certificate) else {
                continue;
            };
            let hash: [u8; 32] = Sha256::digest(certificate.issuer()).into();
            if searched[..searched_count].contains(&hash) {
                continue;
            }
            searched[searched_count] = hash;
            searched_count += 1;
            match anchors::read_bucket(file_system, &hash).await {
                Ok(bytes) => {
                    let anchors = anchors::verify_bucket(trust_key, &hash, &bytes)?;
                    if verify_path(&leaf, &peer, &anchors) {
                        return Ok(not_before(&leaf));
                    }
                }
                Err(Kind::NotFound | Kind::MissingPathComponent | Kind::MissingFinalEntry) => {}
                Err(error) => return Err(error),
            }
        }

        Err(Kind::PermissionDenied)
    }
}

fn verify_path(leaf: &EndEntityCert<'_>, peer: &Peer, anchors: &[TrustAnchor<'_>]) -> bool {
    PathBuilder::new(
        &[&peer.intermediates],
        None,
        &ExtendedKeyUsage::SERVER_AUTH,
        signatures::ALGORITHMS.all,
        anchors,
    )
    .build(leaf, peer.time)
    .is_ok()
}

/// The start of the validity period of a certificate, in Unix seconds. WebPKI
/// gives this value only in the error for a time before it, so ask for a path
/// at the Unix epoch. This checks no signature: call `verify_path` first.
pub(super) fn not_before(leaf: &EndEntityCert<'_>) -> Option<u64> {
    let result = PathBuilder::new(
        &[],
        None,
        &ExtendedKeyUsage::SERVER_AUTH,
        signatures::ALGORITHMS.all,
        &[],
    )
    .build(leaf, UnixTime::since_unix_epoch(Duration::ZERO));
    match result {
        Err(webpki::Error::CertNotValidYet { not_before, .. }) => Some(not_before.as_secs()),
        _ => None,
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        time: UnixTime,
    ) -> core::result::Result<ServerCertVerified, Error> {
        if intermediates.len() >= MAXIMUM_CERTIFICATES
            || end_entity.len() + intermediates.iter().map(|cert| cert.len()).sum::<usize>()
                > MAXIMUM_CERTIFICATE_BYTES
        {
            return Err(Error::InvalidCertificate(CertificateError::BadEncoding));
        }
        let leaf = EndEntityCert::try_from(end_entity)
            .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))?;
        leaf.verify_is_valid_for_subject_name(server_name)
            .map_err(|_| Error::InvalidCertificate(CertificateError::NotValidForName))?;

        // The unbuffered transport resolves the trust anchor asynchronously before
        // transmitting Finished or returning an application-facing connection.
        let peer = Peer {
            end_entity: end_entity.clone().into_owned(),
            intermediates: intermediates
                .iter()
                .cloned()
                .map(CertificateDer::into_owned)
                .collect(),
            time,
        };
        self.peer.lock(|previous| previous.replace(Some(peer)));
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> core::result::Result<HandshakeSignatureValid, Error> {
        Err(PeerIncompatible::Tls12NotOffered.into())
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> core::result::Result<HandshakeSignatureValid, Error> {
        // The RSA PKCS#1 schemes in the advertised list are for certificate
        // signatures. TLS 1.3 requires RSA-PSS for the handshake signature.
        let algorithm = signatures::ALGORITHMS
            .mapping
            .iter()
            .find(|(scheme, _)| *scheme == signature.scheme)
            .filter(|(scheme, _)| {
                !matches!(
                    scheme,
                    SignatureScheme::RSA_PKCS1_SHA256
                        | SignatureScheme::RSA_PKCS1_SHA384
                        | SignatureScheme::RSA_PKCS1_SHA512
                )
            })
            .and_then(|(_, algorithms)| algorithms.first())
            .ok_or(PeerMisbehaved::SignedHandshakeWithUnadvertisedSigScheme)?;
        let leaf = EndEntityCert::try_from(certificate)
            .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))?;
        leaf.verify_signature(*algorithm, message, signature.signature())
            .map_err(|error| {
                Error::InvalidCertificate(match error {
                    webpki::Error::KeyUsageMissingDigitalSignature => {
                        CertificateError::InvalidPurpose
                    }
                    _ => CertificateError::BadSignature,
                })
            })?;
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        signatures::ALGORITHMS.supported_schemes()
    }
}

pub(super) fn config(
    clock: Arc<dyn rustls::time_provider::TimeProvider>,
    verifier: Arc<Verifier>,
) -> core::result::Result<rustls::ClientConfig, Error> {
    let mut configuration =
        rustls::ClientConfig::builder_with_details(Arc::new(super::crypto::provider()), clock)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
    configuration.enable_early_data = false;
    configuration.cert_decompressors.clear();
    configuration.resumption = rustls::client::Resumption::disabled();
    configuration.max_fragment_size = Some(super::MAXIMUM_PLAINTEXT_WRITE + 5);
    Ok(configuration)
}
