use rustls::{ContentType, Error, HandshakeType, InvalidMessage};

pub(super) const MAXIMUM_CERTIFICATES: usize = 8;
pub(super) const MAXIMUM_CERTIFICATE_BYTES: usize = 12 * 1024;
const MAXIMUM_EXTENSION_BYTES: usize = 2 * 1024;
const MAXIMUM_CERTIFICATE_MESSAGE: usize =
    4 + MAXIMUM_CERTIFICATES * 5 + MAXIMUM_CERTIFICATE_BYTES + MAXIMUM_EXTENSION_BYTES;

#[derive(Clone, Copy)]
enum Field {
    Header,
    List,
    CertificateLength,
    ExtensionsLength,
}

pub(super) struct Handshake {
    field: Field,
    bytes: [u8; 4],
    filled: usize,
    skip: usize,
    remaining: usize,
    certificates: usize,
    certificate_bytes: usize,
    extension_bytes: usize,
}

impl Handshake {
    pub(super) const fn new() -> Self {
        Self {
            field: Field::Header,
            bytes: [0; 4],
            filled: 0,
            skip: 0,
            remaining: 0,
            certificates: 0,
            certificate_bytes: 0,
            extension_bytes: 0,
        }
    }

    pub(super) fn inspect_records(&mut self, mut records: &[u8]) -> Result<usize, Error> {
        let length = records.len();
        while let Some(header) = records.first_chunk::<5>() {
            let size = usize::from(u16::from_be_bytes([header[3], header[4]]));
            let Some(record) = records.get(5..5 + size) else {
                break;
            };
            if header[0] == u8::from(ContentType::Handshake) {
                self.inspect_fragment(record, true)?;
            }
            records = &records[5 + size..];
        }
        Ok(length - records.len())
    }

    // Rustls allocates the chain before calling its verifier. Inspect fragments
    // before deframing until Rustls can enforce these limits (Core #1012).
    pub(super) fn inspect_fragment(
        &mut self,
        mut fragment: &[u8],
        plaintext: bool,
    ) -> Result<(), Error> {
        while !fragment.is_empty() {
            if self.skip != 0 {
                let count = self.skip.min(fragment.len());
                self.skip -= count;
                fragment = &fragment[count..];
                continue;
            }

            let width = match self.field {
                Field::Header | Field::List => 4,
                Field::CertificateLength => 3,
                Field::ExtensionsLength => 2,
            };
            let count = (width - self.filled).min(fragment.len());
            self.bytes[self.filled..self.filled + count].copy_from_slice(&fragment[..count]);
            self.filled += count;
            fragment = &fragment[count..];
            if self.filled != width {
                break;
            }
            self.filled = 0;

            let [first, second, third, fourth] = self.bytes;
            let length = u32::from_be_bytes([0, second, third, fourth]) as usize;
            match self.field {
                Field::Header => {
                    let message = HandshakeType::from(first);
                    if plaintext && message != HandshakeType::ServerHello
                        || message == HandshakeType::CompressedCertificate
                    {
                        return Err(InvalidMessage::UnexpectedMessage("handshake message").into());
                    }
                    if message == HandshakeType::Certificate {
                        if !(4..=MAXIMUM_CERTIFICATE_MESSAGE).contains(&length) {
                            return Err(InvalidMessage::CertificatePayloadTooLarge.into());
                        }
                        self.remaining = length - 4;
                        self.certificates = 0;
                        self.certificate_bytes = 0;
                        self.extension_bytes = 0;
                        self.field = Field::List;
                    } else {
                        self.skip = length;
                    }
                }
                Field::List => {
                    // A server must send an empty certificate request context.
                    if first != 0 {
                        return Err(InvalidMessage::InvalidCertRequest.into());
                    }
                    if length != self.remaining {
                        return Err(
                            InvalidMessage::UnexpectedMessage("certificate list length").into()
                        );
                    }
                    self.next_certificate()?;
                }
                Field::CertificateLength => {
                    self.certificates += 1;
                    self.skip = u32::from_be_bytes([0, first, second, third]) as usize;
                    self.certificate_bytes += self.skip;
                    if self.certificates > MAXIMUM_CERTIFICATES
                        || self.certificate_bytes > MAXIMUM_CERTIFICATE_BYTES
                    {
                        return Err(InvalidMessage::CertificatePayloadTooLarge.into());
                    }
                    self.consume(3 + self.skip + 2)?;
                    self.field = Field::ExtensionsLength;
                }
                Field::ExtensionsLength => {
                    self.skip = usize::from(u16::from_be_bytes([first, second]));
                    self.extension_bytes += self.skip;
                    if self.extension_bytes > MAXIMUM_EXTENSION_BYTES {
                        return Err(InvalidMessage::CertificatePayloadTooLarge.into());
                    }
                    self.consume(self.skip)?;
                    self.next_certificate()?;
                }
            }
        }
        Ok(())
    }

    fn consume(&mut self, length: usize) -> Result<(), Error> {
        self.remaining = self
            .remaining
            .checked_sub(length)
            .ok_or(InvalidMessage::MessageTooShort)?;
        Ok(())
    }

    fn next_certificate(&mut self) -> Result<(), Error> {
        self.field = match self.remaining {
            0 => Field::Header,
            1..5 => return Err(InvalidMessage::MessageTooShort.into()),
            _ => Field::CertificateLength,
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_plaintext_records_across_fragmented_handshake_headers() {
        let mut handshake = Handshake::new();
        let first = [22, 3, 3, 0, 2, 2, 0];
        assert_eq!(handshake.inspect_records(&first[..6]), Ok(0));
        assert_eq!(handshake.inspect_records(&first), Ok(first.len()));
        let second = [22, 3, 3, 0, 5, 0, 1, 0, 11, 0];
        assert_eq!(handshake.inspect_records(&second), Ok(second.len()));
        let third = [22, 3, 3, 0, 2, 0, 4];
        assert!(handshake.inspect_records(&third).is_err());
    }

    #[test]
    fn checks_each_certificate_field_across_fragments() {
        let mut handshake = Handshake::new();
        let certificate = [11, 0, 0, 12, 0, 0, 0, 8, 0, 0, 3, 1, 2, 3, 0, 0];
        for byte in certificate {
            handshake.inspect_fragment(&[byte], false).unwrap();
        }
        // An empty encrypted extension list is the next handshake message.
        handshake
            .inspect_fragment(&[8, 0, 0, 2, 0, 0], false)
            .unwrap();
        assert!(handshake.inspect_fragment(&[25, 0, 0, 0], false).is_err());
    }

    #[test]
    fn checks_multiple_handshake_messages_in_one_fragment() {
        let messages = [
            8, 0, 0, 2, 0, 0, // EncryptedExtensions
            11, 0, 0, 10, 0, 0, 0, 6, 0, 0, 1, 42, 0, 0, // Certificate
            25, 0, 0, 0, // CompressedCertificate
        ];
        assert_eq!(
            Handshake::new().inspect_fragment(&messages[..messages.len() - 4], false),
            Ok(())
        );
        assert_eq!(
            Handshake::new().inspect_fragment(&messages, false),
            Err(InvalidMessage::UnexpectedMessage("handshake message").into())
        );
    }

    #[test]
    fn rejects_a_certificate_list_shorter_than_its_message() {
        let mut handshake = Handshake::new();
        let certificate = [11, 0, 0, 12, 0, 0, 0, 7, 0, 0, 3, 1, 2, 3, 0, 0];
        assert_eq!(
            handshake.inspect_fragment(&certificate, false),
            Err(InvalidMessage::UnexpectedMessage("certificate list length").into())
        );
    }

    #[test]
    fn bounds_certificate_entry_extensions() {
        for (extension_bytes, expected) in [
            (2048_u16, Ok(())),
            (2049, Err(InvalidMessage::CertificatePayloadTooLarge.into())),
        ] {
            let list_length = 6 + extension_bytes;
            let [message_high, message_low] = (4 + list_length).to_be_bytes();
            let [list_high, list_low] = list_length.to_be_bytes();
            let [extension_high, extension_low] = extension_bytes.to_be_bytes();
            let mut certificate = alloc::vec![
                11,
                0,
                message_high,
                message_low,
                0,
                0,
                list_high,
                list_low,
                0,
                0,
                1,
                42,
                extension_high,
                extension_low,
            ];
            certificate.resize(certificate.len() + usize::from(extension_bytes), 0);
            assert_eq!(
                Handshake::new().inspect_fragment(&certificate, false),
                expected
            );
        }
    }
}
