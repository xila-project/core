use pkcs1::{RsaPublicKeyRef, der::Decode};
use rsa::{BoxedUint, Pkcs1v15Sign, Pss, PublicKey};
use rustls::{
    SignatureScheme,
    crypto::WebPkiSupportedAlgorithms,
    pki_types::{AlgorithmIdentifier, InvalidSignature, SignatureVerificationAlgorithm, alg_id},
};
use sha2::{Digest, Sha256, Sha384, Sha512};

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

/// The public key, when it is within the limits.
fn rsa_key(public_key: &[u8], signature: &[u8]) -> Option<PublicKey> {
    // Bound work on keys received from the network before modular arithmetic.
    if public_key.len() > 550 || signature.len() > 512 {
        return None;
    }
    let key = RsaPublicKeyRef::from_der(public_key).ok()?;
    let number = |bytes: &[u8]| BoxedUint::from_be_slice(bytes, bytes.len() as u32 * 8).ok();
    let exponent = number(key.public_exponent.as_bytes())?;
    if exponent.bit_width() > 32 {
        return None;
    }
    PublicKey::new_with_size_limits(number(key.modulus.as_bytes())?, exponent, 2048..=4096).ok()
}

macro_rules! rsa {
    ($name:ident, $scheme:expr, $hash:ident) => {
        const $name: &dyn SignatureVerificationAlgorithm = &Algorithm {
            public_key: alg_id::RSA_ENCRYPTION,
            signature: alg_id::$name,
            verify: |public_key, message, signature| {
                rsa_key(public_key, signature)
                    .and_then(|key| key.verify($scheme, &$hash::digest(message), signature).ok())
                    .ok_or(InvalidSignature)
            },
        };
    };
}

ecdsa!(P256_SHA256, p256, ECDSA_P256, ECDSA_SHA256);
ecdsa!(P384_SHA384, p384, ECDSA_P384, ECDSA_SHA384);
rsa!(RSA_PKCS1_SHA256, Pkcs1v15Sign::new::<Sha256>(), Sha256);
rsa!(RSA_PKCS1_SHA384, Pkcs1v15Sign::new::<Sha384>(), Sha384);
rsa!(RSA_PKCS1_SHA512, Pkcs1v15Sign::new::<Sha512>(), Sha512);
rsa!(RSA_PSS_SHA256, Pss::<Sha256>::new(), Sha256);
rsa!(RSA_PSS_SHA384, Pss::<Sha384>::new(), Sha384);
rsa!(RSA_PSS_SHA512, Pss::<Sha512>::new(), Sha512);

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

        // Signatures of this key with another encoding of the digest or another salt length.
        let digest = Sha256::digest(MESSAGE);
        // DigestInfo with SHA-256, with and without the NULL parameters.
        let with_null =
            b"\x30\x31\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x05\x00\x04\x20";
        let without_null = b"\x30\x2f\x30\x0b\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x04\x20";
        for (prefix, accepted) in [(&with_null[..], true), (without_null, false), (b"", false)] {
            let signature = private_key
                .sign(Pkcs1v15Sign::new_unprefixed(), &[prefix, &digest].concat())
                .unwrap();
            assert_eq!(
                RSA_PKCS1_SHA256
                    .verify_signature(key.der_bytes(), MESSAGE, &signature)
                    .is_ok(),
                accepted,
                "prefix of {} bytes",
                prefix.len()
            );
        }
        macro_rules! check_salt_lengths {
            ($algorithm:ident, $hash:ident, $length:literal) => {
                for salt_length in [0, $length - 1, $length, $length + 1] {
                    let scheme = Pss::<$hash>::new_with_salt(salt_length);
                    let signature = private_key
                        .sign_with_rng(&mut random, scheme, &$hash::digest(MESSAGE))
                        .unwrap();
                    assert_eq!(
                        $algorithm
                            .verify_signature(key.der_bytes(), MESSAGE, &signature)
                            .is_ok(),
                        salt_length == $length,
                        "{:?} with a salt of {salt_length} bytes",
                        $algorithm
                    );
                }
            };
        }
        check_salt_lengths!(RSA_PSS_SHA256, Sha256, 32);
        check_salt_lengths!(RSA_PSS_SHA384, Sha384, 48);
        check_salt_lengths!(RSA_PSS_SHA512, Sha512, 64);
    }

    /// `length` bits: the highest bit and the lowest bit are set.
    fn odd_number(length: usize) -> Vec<u8> {
        let mut number = alloc::vec![0; length.div_ceil(8)];
        number[0] = 1 << ((length - 1) % 8);
        *number.last_mut().unwrap() |= 1;
        number
    }

    /// One DER element.
    fn element(tag: u8, content: &[u8]) -> Vec<u8> {
        let length = (content.len() as u16).to_be_bytes();
        let header: &[u8] = match content.len() {
            0..0x80 => &[tag, length[1]],
            _ => &[tag, 0x82, length[0], length[1]],
        };
        [header, content].concat()
    }

    /// A key with these INTEGER contents. A leading zero keeps a number positive.
    fn rsa_public_key(modulus: &[u8], exponent: &[u8]) -> Vec<u8> {
        element(0x30, &[element(2, modulus), element(2, exponent)].concat())
    }

    #[test]
    fn rsa_keys_have_limits() {
        let positive = |number: Vec<u8>| match number[0] {
            0x80.. => [&[0][..], &number].concat(),
            _ => number,
        };
        let modulus = |length| positive(odd_number(length));
        let valid = modulus(2048);
        let mut even = valid.clone();
        *even.last_mut().unwrap() = 0;
        const EXPONENT: &[u8] = &[1, 0, 1];

        for (name, modulus, exponent, accepted) in [
            ("2047-bit modulus", modulus(2047), EXPONENT, false),
            ("2048-bit modulus", valid.clone(), EXPONENT, true),
            ("4096-bit modulus", modulus(4096), EXPONENT, true),
            ("4097-bit modulus", modulus(4097), EXPONENT, false),
            ("even modulus", even, EXPONENT, false),
            ("negative modulus", odd_number(2048), EXPONENT, false),
            ("zero modulus", alloc::vec![0], EXPONENT, false),
            ("empty modulus", Vec::new(), EXPONENT, false),
            ("long modulus", [&[0], &valid[..]].concat(), EXPONENT, false),
            ("exponent 0", valid.clone(), &[0], false),
            ("exponent 1", valid.clone(), &[1], false),
            ("exponent 2", valid.clone(), &[2], false),
            ("exponent 3", valid.clone(), &[3], true),
            ("negative exponent", valid.clone(), &[0xff], false),
            (
                "32-bit exponent",
                valid.clone(),
                &[0, 255, 255, 255, 255],
                true,
            ),
            ("33-bit exponent", valid.clone(), &[1, 0, 0, 0, 1], false),
        ] {
            let key = rsa_public_key(&modulus, exponent);
            assert_eq!(rsa_key(&key, &[0; 512]).is_some(), accepted, "{name}");
        }

        let key = rsa_public_key(&valid, EXPONENT);
        assert!(rsa_key(&key, &[0; 513]).is_none(), "long signature");
        assert!(rsa_key(&key[..key.len() - 1], &[]).is_none(), "short key");
        assert!(
            rsa_key(&[&key[..], &[0]].concat(), &[]).is_none(),
            "trailing byte"
        );
        let numbers = [element(2, &valid), element(2, EXPONENT), element(2, &[1])].concat();
        assert!(
            rsa_key(&element(0x30, &numbers), &[]).is_none(),
            "third number"
        );
        let numbers = [element(2, &valid), element(2, &[0; 300])].concat();
        assert!(
            rsa_key(&element(0x30, &numbers), &[]).is_none(),
            "exponent of 300 zero bytes"
        );
    }
}
