use rsa::{PublicKey, pkcs1::DecodeRsaPublicKey, traits::PublicKeyParts};
use rustls::{
    SignatureScheme,
    crypto::WebPkiSupportedAlgorithms,
    pki_types::{AlgorithmIdentifier, InvalidSignature, SignatureVerificationAlgorithm, alg_id},
};
use sha2::{Sha256, Sha384, Sha512};

type VerifySignature = fn(&[u8], &[u8], &[u8]) -> Result<(), InvalidSignature>;

#[derive(Debug)]
struct Algorithm {
    public_key: AlgorithmIdentifier,
    signature: AlgorithmIdentifier,
    verify: VerifySignature,
}

impl SignatureVerificationAlgorithm for Algorithm {
    fn verify_signature(
        &self,
        public_key: &[u8],
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), InvalidSignature> {
        (self.verify)(public_key, message, signature)
    }

    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        self.public_key
    }

    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        self.signature
    }
}

macro_rules! ecdsa {
    ($name:ident, $curve:ident, $key:ident, $signature:ident) => {
        const $name: &dyn SignatureVerificationAlgorithm = &Algorithm {
            public_key: alg_id::$key,
            signature: alg_id::$signature,
            verify: |public_key, message, signature| {
                use $curve::ecdsa::{Signature, VerifyingKey, signature::Verifier};
                let key =
                    VerifyingKey::from_sec1_bytes(public_key).map_err(|_| InvalidSignature)?;
                let signature = Signature::from_der(signature).map_err(|_| InvalidSignature)?;
                key.verify(message, &signature)
                    .map_err(|_| InvalidSignature)
            },
        };
    };
}

macro_rules! rsa {
    ($name:ident, $scheme:ident, $hash:ident) => {
        const $name: &dyn SignatureVerificationAlgorithm = &Algorithm {
            public_key: alg_id::RSA_ENCRYPTION,
            signature: alg_id::$name,
            verify: |public_key, message, signature| {
                use rsa::signature::Verifier;
                use rsa::$scheme::{Signature, VerifyingKey};
                // Bound work on keys received from the network before modular arithmetic.
                if public_key.len() > 550 || signature.len() > 512 {
                    return Err(InvalidSignature);
                }
                let key = PublicKey::from_pkcs1_der(public_key).map_err(|_| InvalidSignature)?;
                if !(2048..=4096).contains(&key.n().bit_width()) || key.e().bit_width() > 32 {
                    return Err(InvalidSignature);
                }
                let signature = Signature::try_from(signature).map_err(|_| InvalidSignature)?;
                VerifyingKey::<$hash>::new(key)
                    .verify(message, &signature)
                    .map_err(|_| InvalidSignature)
            },
        };
    };
}

ecdsa!(P256_SHA256, p256, ECDSA_P256, ECDSA_SHA256);
ecdsa!(P384_SHA384, p384, ECDSA_P384, ECDSA_SHA384);
rsa!(RSA_PKCS1_SHA256, pkcs1v15, Sha256);
rsa!(RSA_PKCS1_SHA384, pkcs1v15, Sha384);
rsa!(RSA_PKCS1_SHA512, pkcs1v15, Sha512);
rsa!(RSA_PSS_SHA256, pss, Sha256);
rsa!(RSA_PSS_SHA384, pss, Sha384);
rsa!(RSA_PSS_SHA512, pss, Sha512);

pub(super) const ALGORITHMS: WebPkiSupportedAlgorithms = WebPkiSupportedAlgorithms {
    all: &[
        P256_SHA256,
        P384_SHA384,
        RSA_PKCS1_SHA256,
        RSA_PKCS1_SHA384,
        RSA_PKCS1_SHA512,
        RSA_PSS_SHA256,
        RSA_PSS_SHA384,
        RSA_PSS_SHA512,
    ],
    mapping: &[
        (SignatureScheme::ECDSA_NISTP256_SHA256, &[P256_SHA256]),
        (SignatureScheme::ECDSA_NISTP384_SHA384, &[P384_SHA384]),
        (SignatureScheme::RSA_PSS_SHA256, &[RSA_PSS_SHA256]),
        (SignatureScheme::RSA_PSS_SHA384, &[RSA_PSS_SHA384]),
        (SignatureScheme::RSA_PSS_SHA512, &[RSA_PSS_SHA512]),
        (SignatureScheme::RSA_PKCS1_SHA256, &[RSA_PKCS1_SHA256]),
        (SignatureScheme::RSA_PKCS1_SHA384, &[RSA_PKCS1_SHA384]),
        (SignatureScheme::RSA_PKCS1_SHA512, &[RSA_PKCS1_SHA512]),
    ],
};

#[cfg(all(test, not(any(target_os = "none", target_family = "wasm"))))]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use rcgen::{KeyPair, PublicKeyData, SigningKey};
    use rsa::{
        pkcs8::EncodePrivateKey,
        signature::{RandomizedSigner, SignatureEncoding},
    };
    use rustls::pki_types::PrivatePkcs8KeyDer;

    const MESSAGE: &[u8] = b"signed message";

    /// The algorithm accepts the signature of the message, and nothing else.
    fn check(algorithm: &dyn SignatureVerificationAlgorithm, key: &KeyPair, signature: Vec<u8>) {
        let public_key = key.der_bytes();
        let verify = |message: &[u8], signature: &[u8]| {
            algorithm.verify_signature(public_key, message, signature)
        };
        assert!(verify(MESSAGE, &signature).is_ok(), "{algorithm:?}");
        assert!(verify(b"other message", &signature).is_err());
        assert!(verify(MESSAGE, &signature[..signature.len() - 1]).is_err());
        let mut changed = signature;
        *changed.last_mut().unwrap() ^= 1;
        assert!(verify(MESSAGE, &changed).is_err());
    }

    #[test]
    fn ecdsa_rejects_wrong_signatures() {
        for (algorithm, parameters) in [
            (P256_SHA256, &rcgen::PKCS_ECDSA_P256_SHA256),
            (P384_SHA384, &rcgen::PKCS_ECDSA_P384_SHA384),
        ] {
            let key = KeyPair::generate_for(parameters).unwrap();
            check(algorithm, &key, key.sign(MESSAGE).unwrap());
            // The signature of another key.
            let other = KeyPair::generate_for(parameters).unwrap();
            let signature = other.sign(MESSAGE).unwrap();
            assert!(
                algorithm
                    .verify_signature(key.der_bytes(), MESSAGE, &signature)
                    .is_err()
            );
        }
    }

    #[test]
    fn rsa_rejects_wrong_signatures() {
        let mut random = rand_core::UnwrapErr(getrandom::SysRng);
        let private_key = rsa::PrivateKey::new(&mut random, 2048).unwrap();
        let der = private_key.to_pkcs8_der().unwrap();
        let key = KeyPair::try_from(&PrivatePkcs8KeyDer::from(der.as_bytes())).unwrap();

        macro_rules! check_scheme {
            ($algorithm:ident, $scheme:ident, $hash:ident) => {
                let signature = rsa::$scheme::SigningKey::<$hash>::new(private_key.clone())
                    .sign_with_rng(&mut random, MESSAGE)
                    .to_bytes();
                check($algorithm, &key, signature.into_vec());
            };
        }
        check_scheme!(RSA_PKCS1_SHA256, pkcs1v15, Sha256);
        check_scheme!(RSA_PKCS1_SHA384, pkcs1v15, Sha384);
        check_scheme!(RSA_PKCS1_SHA512, pkcs1v15, Sha512);
        check_scheme!(RSA_PSS_SHA256, pss, Sha256);
        check_scheme!(RSA_PSS_SHA384, pss, Sha384);
        check_scheme!(RSA_PSS_SHA512, pss, Sha512);
    }
}
