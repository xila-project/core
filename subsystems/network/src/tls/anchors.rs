use alloc::vec::Vec;
use ed25519_dalek::{Signature, VerifyingKey};
use file_system::{AccessFlags, Path, Permission, Statistics};
use io_error::{Kind, Result};
use rustls::pki_types::TrustAnchor;
use sha2::{Digest, Sha256};
use virtual_file_system::VirtualFileSystem;

pub(super) const DIRECTORY: &str = "/system/trust/anchors";
pub(super) const DOMAIN: &[u8] = b"XILA-TLS-ANCHORS-V1\0";
const MAXIMUM_BUCKET_SIZE: usize = 4096;
const MAXIMUM_ANCHORS_PER_BUCKET: usize = 8;

const ROOT_TASK: task::TaskIdentifier = task::Manager::ROOT_TASK_IDENTIFIER;

pub(super) fn bucket_name(hash: &[u8; 32]) -> [u8; 64] {
    const HEXADECIMAL: &[u8; 16] = b"0123456789abcdef";
    let mut name = [0; 64];
    for (pair, &byte) in name.as_chunks_mut::<2>().0.iter_mut().zip(hash) {
        pair[0] = HEXADECIMAL[usize::from(byte >> 4)];
        pair[1] = HEXADECIMAL[usize::from(byte & 15)];
    }
    name
}

fn root_only(statistics: &Statistics, kind: file_system::Kind) -> bool {
    statistics.kind == kind
        && statistics.user == users::UserIdentifier::ROOT
        && !statistics
            .permissions
            .get_group()
            .contains(Permission::Write)
        && !statistics
            .permissions
            .get_others()
            .contains(Permission::Write)
}

pub(super) async fn store_exists(file_system: &VirtualFileSystem) -> Result<bool> {
    for directory in ["/system/trust", DIRECTORY] {
        match file_system
            .get_link_statistics_for_task(ROOT_TASK, &Path::from_str(directory))
            .await
        {
            Ok(statistics) if root_only(&statistics, file_system::Kind::Directory) => {}
            Ok(_) => return Err(Kind::PermissionDenied),
            Err(Kind::NotFound | Kind::MissingPathComponent | Kind::MissingFinalEntry) => {
                return Ok(false);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

pub(super) async fn read_bucket(
    file_system: &VirtualFileSystem,
    hash: &[u8; 32],
) -> Result<Vec<u8>> {
    let name = bucket_name(hash);
    let path = Path::from_str(core::str::from_utf8(&name).map_err(|_| Kind::InvalidPath)?);
    let mut file = file_system
        .open_beneath_with_lookup(
            &path,
            AccessFlags::Read.into(),
            ROOT_TASK,
            Path::from_str(DIRECTORY),
            false,
        )
        .await?;
    let result = async {
        let statistics = file.get_statistics().await?;
        if !root_only(&statistics, file_system::Kind::File) {
            return Err(Kind::PermissionDenied);
        }
        let length = usize::try_from(statistics.size).map_err(|_| Kind::FileTooLarge)?;
        if length > MAXIMUM_BUCKET_SIZE {
            return Err(Kind::FileTooLarge);
        }
        let mut bytes = super::buffer(length)?;
        let mut offset = 0;
        while offset < length {
            let count = file.read(&mut bytes[offset..]).await?;
            if count == 0 {
                return Err(Kind::CorruptData);
            }
            offset += count;
        }
        Ok(bytes)
    }
    .await;
    let closed = file.close(file_system).await;
    result.and_then(|bytes| closed.map(|()| bytes))
}

pub(super) fn verify_bucket<'a>(
    key: &VerifyingKey,
    hash: &[u8; 32],
    bytes: &'a [u8],
) -> Result<Vec<TrustAnchor<'a>>> {
    let (signature, message) = bytes
        .split_first_chunk::<64>()
        .ok_or(Kind::PermissionDenied)?;
    let records = message.strip_prefix(DOMAIN).ok_or(Kind::PermissionDenied)?;
    key.verify_strict(message, &Signature::from_bytes(signature))
        .map_err(|_| Kind::PermissionDenied)?;

    let mut anchors = Vec::new();
    let mut fields = records;
    while !fields.is_empty() {
        if anchors.len() == MAXIMUM_ANCHORS_PER_BUCKET {
            return Err(Kind::InvalidData);
        }
        let subject = read_field(&mut fields)?;
        let key = read_field(&mut fields)?;
        let constraints = read_field(&mut fields)?;
        if subject.is_empty() || key.is_empty() || &Sha256::digest(subject)[..] != hash {
            return Err(Kind::InvalidData);
        }
        anchors.try_reserve(1).map_err(|_| Kind::OutOfMemory)?;
        anchors.push(TrustAnchor {
            subject: subject.into(),
            subject_public_key_info: key.into(),
            name_constraints: (!constraints.is_empty()).then(|| constraints.into()),
        });
    }
    if anchors.is_empty() {
        return Err(Kind::InvalidData);
    }
    Ok(anchors)
}

fn read_field<'a>(fields: &mut &'a [u8]) -> Result<&'a [u8]> {
    let (length, rest) = fields.split_first_chunk::<2>().ok_or(Kind::InvalidData)?;
    let (value, rest) = rest
        .split_at_checked(usize::from(u16::from_be_bytes(*length)))
        .ok_or(Kind::InvalidData)?;
    *fields = rest;
    Ok(value)
}
