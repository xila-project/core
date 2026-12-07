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
