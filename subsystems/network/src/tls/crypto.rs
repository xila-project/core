use aes_gcm::{Aes128Gcm, KeyInit, aead::AeadInOut};
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec;
use embassy_sync::once_lock::OnceLock;
use file_system::{DirectCharacterDevice, DirectSynchronousOperations};
use io_error::{Kind, Result};
use p256::{
    PublicKey, SecretKey,
    elliptic_curve::{
        sec1::{Sec1Point, ToSec1Point},
        zeroize::Zeroizing,
    },
};
use rustls::{
    CipherSuite, ContentType, Error, NamedGroup, SupportedCipherSuite, Tls13CipherSuite,
    crypto::{
        ActiveKeyExchange, CipherSuiteCommon, CryptoProvider, GetRandomFailed, KeyProvider,
        SecureRandom, SharedSecret, SupportedKxGroup,
        cipher::{
            AeadKey, InboundOpaqueMessage, InboundPlainMessage, Iv, MessageDecrypter,
            MessageEncrypter, Nonce, OutboundOpaqueMessage, OutboundPlainMessage, PrefixedPayload,
            Tls13AeadAlgorithm, UnsupportedOperationError, make_tls13_aad,
        },
        hash, hmac,
        tls13::HkdfUsingHmac,
    },
    pki_types::PrivateKeyDer,
    sign::SigningKey,
};
use sha2::{Digest, Sha256};

use super::{handshake::Handshake, signatures};

static RANDOM_DEVICE: OnceLock<&'static dyn DirectCharacterDevice> = OnceLock::new();

pub(super) fn register_random_device(device: &'static dyn DirectCharacterDevice) -> Result<()> {
    let current = RANDOM_DEVICE.get_or_init(|| device);
    if !core::ptr::eq(*current, device) {
        return Err(Kind::InvalidState);
    }
    Ok(())
}

pub(super) fn provider() -> CryptoProvider {
    CryptoProvider {
        cipher_suites: vec![SupportedCipherSuite::Tls13(&Tls13CipherSuite {
            common: CipherSuiteCommon {
                suite: CipherSuite::TLS13_AES_128_GCM_SHA256,
                hash_provider: &Sha256Hash,
                confidentiality_limit: 1 << 23,
            },
            hkdf_provider: &HkdfUsingHmac(&Sha256Hmac),
            aead_alg: &Aes128,
            quic: None,
        })],
        kx_groups: vec![&P256],
        signature_verification_algorithms: signatures::ALGORITHMS,
        secure_random: &SystemRandom,
        key_provider: &ClientWithoutPrivateKey,
    }
}

#[derive(Debug)]
struct SystemRandom;

impl SecureRandom for SystemRandom {
    fn fill(&self, destination: &mut [u8]) -> core::result::Result<(), GetRandomFailed> {
        let device = RANDOM_DEVICE.try_get().ok_or(GetRandomFailed)?;
        if device
            .read_sync(destination, 0)
            .map_err(|_| GetRandomFailed)?
            != destination.len()
        {
            return Err(GetRandomFailed);
        }
        Ok(())
    }
}

#[derive(Debug)]
struct ClientWithoutPrivateKey;

impl KeyProvider for ClientWithoutPrivateKey {
    fn load_private_key(
        &self,
        _: PrivateKeyDer<'static>,
    ) -> core::result::Result<Arc<dyn SigningKey>, Error> {
        Err(Error::General("TLS client keys are unsupported".into()))
    }
}

#[derive(Debug)]
struct P256;

impl SupportedKxGroup for P256 {
    fn start(&self) -> core::result::Result<Box<dyn ActiveKeyExchange>, Error> {
        let mut bytes = Zeroizing::new([0; 32]);
        for _ in 0..8 {
            SystemRandom.fill(bytes.as_mut())?;
            if let Ok(secret) = SecretKey::from_slice(bytes.as_ref()) {
                let public = secret.public_key().to_sec1_point(false);
                return Ok(Box::new(P256Exchange { secret, public }));
            }
        }
        Err(Error::FailedToGetRandomBytes)
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::secp256r1
    }
}

struct P256Exchange {
    secret: SecretKey,
    public: Sec1Point<p256::NistP256>,
}

impl ActiveKeyExchange for P256Exchange {
    fn complete(
        self: Box<Self>,
        peer_public_key: &[u8],
    ) -> core::result::Result<SharedSecret, Error> {
        if peer_public_key.len() != 65 || peer_public_key[0] != 4 {
            return Err(Error::PeerMisbehaved(
                rustls::PeerMisbehaved::InvalidKeyShare,
            ));
        }
        let peer = PublicKey::from_sec1_bytes(peer_public_key)
            .map_err(|_| Error::PeerMisbehaved(rustls::PeerMisbehaved::InvalidKeyShare))?;
        let shared = p256::ecdh::diffie_hellman(self.secret.to_nonzero_scalar(), peer.as_affine());
        Ok(SharedSecret::from(&shared.raw_secret_bytes()[..]))
    }

    fn pub_key(&self) -> &[u8] {
        self.public.as_bytes()
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::secp256r1
    }
}

struct Sha256Hash;

impl hash::Hash for Sha256Hash {
    fn start(&self) -> Box<dyn hash::Context> {
        Box::new(Sha256Context(Sha256::new()))
    }

    fn hash(&self, bytes: &[u8]) -> hash::Output {
        hash::Output::new(&Sha256::digest(bytes))
    }

    fn output_len(&self) -> usize {
        32
    }

    fn algorithm(&self) -> hash::HashAlgorithm {
        hash::HashAlgorithm::SHA256
    }
}

#[derive(Clone)]
struct Sha256Context(Sha256);

impl hash::Context for Sha256Context {
    fn fork_finish(&self) -> hash::Output {
        hash::Output::new(&self.0.clone().finalize())
    }

    fn fork(&self) -> Box<dyn hash::Context> {
        Box::new(self.clone())
    }

    fn finish(self: Box<Self>) -> hash::Output {
        hash::Output::new(&self.0.finalize())
    }

    fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
}

struct Sha256Hmac;

impl hmac::Hmac for Sha256Hmac {
    fn with_key(&self, key: &[u8]) -> Box<dyn hmac::Key> {
        Box::new(Sha256HmacKey(
            ::hmac::Hmac::new_from_slice(key).expect("HMAC accepts any key length"),
        ))
    }

    fn hash_output_len(&self) -> usize {
        32
    }
}

struct Sha256HmacKey(::hmac::Hmac<Sha256>);

impl hmac::Key for Sha256HmacKey {
    fn sign_concat(&self, first: &[u8], middle: &[&[u8]], last: &[u8]) -> hmac::Tag {
        use ::hmac::Mac;
        let mut mac = self.0.clone();
        mac.update(first);
        for part in middle {
            mac.update(part);
        }
        mac.update(last);
        hmac::Tag::new(&mac.finalize().into_bytes())
    }

    fn tag_len(&self) -> usize {
        32
    }
}

struct Aes128;

impl Tls13AeadAlgorithm for Aes128 {
    fn encrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageEncrypter> {
        Box::new(Aes128Record(
            Aes128Gcm::new_from_slice(key.as_ref()).expect("AES-128 uses a 16-byte key"),
            iv,
        ))
    }

    fn decrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageDecrypter> {
        Box::new(Aes128Decrypter {
            cipher: Aes128Gcm::new_from_slice(key.as_ref()).expect("AES-128 uses a 16-byte key"),
            iv,
            handshake: Handshake::new(),
        })
    }

    fn key_len(&self) -> usize {
        16
    }

    fn extract_keys(
        &self,
        _: AeadKey,
        _: Iv,
    ) -> core::result::Result<rustls::ConnectionTrafficSecrets, UnsupportedOperationError> {
        Err(UnsupportedOperationError)
    }
}

const TAG_LENGTH: usize = 16;
struct Aes128Record(Aes128Gcm, Iv);

impl MessageEncrypter for Aes128Record {
    fn encrypt(
        &mut self,
        message: OutboundPlainMessage<'_>,
        sequence: u64,
    ) -> core::result::Result<OutboundOpaqueMessage, Error> {
        let length = self.encrypted_payload_len(message.payload.len());
        let mut payload = PrefixedPayload::with_capacity(length);
        payload.extend_from_chunks(&message.payload);
        payload.extend_from_slice(&[u8::from(message.typ)]);
        let nonce = Nonce::new(&self.1, sequence);
        let tag = self
            .0
            .encrypt_inout_detached(
                (&nonce.0).into(),
                &make_tls13_aad(length),
                payload.as_mut().into(),
            )
            .map_err(|_| Error::EncryptError)?;
        payload.extend_from_slice(&tag);
        Ok(OutboundOpaqueMessage::new(
            rustls::ContentType::ApplicationData,
            rustls::ProtocolVersion::TLSv1_2,
            payload,
        ))
    }

    fn encrypted_payload_len(&self, length: usize) -> usize {
        length + 1 + TAG_LENGTH
    }
}

struct Aes128Decrypter {
    cipher: Aes128Gcm,
    iv: Iv,
    handshake: Handshake,
}

impl MessageDecrypter for Aes128Decrypter {
    fn decrypt<'a>(
        &mut self,
        mut message: InboundOpaqueMessage<'a>,
        sequence: u64,
    ) -> core::result::Result<InboundPlainMessage<'a>, Error> {
        if message.typ != ContentType::ApplicationData {
            return Err(Error::DecryptError);
        }
        let length = message.payload.len();
        let plaintext_length = length.checked_sub(TAG_LENGTH).ok_or(Error::DecryptError)?;
        let (plaintext, tag) = message.payload.split_at_mut(plaintext_length);
        let nonce = Nonce::new(&self.iv, sequence);
        self.cipher
            .decrypt_inout_detached(
                (&nonce.0).into(),
                &make_tls13_aad(length),
                plaintext.into(),
                (&*<&mut [u8; TAG_LENGTH]>::try_from(tag).expect("validated tag length")).into(),
            )
            .map_err(|_| Error::DecryptError)?;
        message.payload.truncate(plaintext_length);
        let plaintext = message.into_tls13_unpadded_message()?;
        if plaintext.typ == ContentType::Handshake {
            self.handshake.inspect_fragment(plaintext.payload, false)?;
        }
        Ok(plaintext)
    }
}
