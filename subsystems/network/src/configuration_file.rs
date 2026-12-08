//! Reading a configuration file of a network service.
//!
//! The services keep their settings in `/configuration/system/<service>.json`.
//! Only root may have written such a file. A file that another user could have
//! written is not read.

use alloc::{string::String, vec};
use file_system::{AccessFlags, Kind, Permission, Statistics};
use io_error::Result;
use task::TaskIdentifier;
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::{File, VirtualFileSystem};

/// Whether only root can have written a file: it belongs to root, others may
/// not write it, and its group may only if it is root's group.
fn is_written_by_root_only(statistics: &Statistics) -> bool {
    statistics.user == UserIdentifier::ROOT
        && !statistics
            .permissions
            .get_others()
            .contains(Permission::Write)
        && (statistics.group == GroupIdentifier::ROOT
            || !statistics
                .permissions
                .get_group()
                .contains(Permission::Write))
}

/// Read a configuration file as text. Return `None` when the file does not
/// exist. A file of more than `maximum_size` bytes is `FileTooLarge`, one that
/// is not a regular file written by root only is `PermissionDenied`, and one
/// that is not UTF-8 is `InvalidData`.
pub(crate) async fn read_text(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &str,
    maximum_size: usize,
) -> Result<Option<String>> {
    let mut file = match File::open(virtual_file_system, task, path, AccessFlags::Read.into()).await
    {
        Ok(file) => file,
        Err(io_error::Kind::NotFound) => return Ok(None),
        Err(error) => return Err(error),
    };

    let result = async {
        let statistics = file.get_statistics().await?;
        if statistics.kind != Kind::File || !is_written_by_root_only(&statistics) {
            return Err(io_error::Kind::PermissionDenied);
        }
        // The buffer is allocated once, on the heap, outside the task stack.
        let mut contents = vec![0u8; maximum_size + 1];
        let mut length = 0;
        while length < contents.len() {
            let received = file.read(&mut contents[length..]).await?;
            if received == 0 {
                break;
            }
            length += received;
        }
        if length > maximum_size {
            return Err(io_error::Kind::FileTooLarge);
        }
        contents.truncate(length);
        String::from_utf8(contents).map_err(|_| io_error::Kind::InvalidData)
    }
    .await;

    let closed = file.close(virtual_file_system).await;
    result.and_then(|text| closed.map(|()| Some(text)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use file_system::{Kind, Permissions, Time};

    fn statistics(user: u16, group: u16, permissions: u16) -> Statistics {
        Statistics::new(
            0,
            1,
            10,
            Time::new(0),
            Time::new(0),
            Time::new(0),
            Time::new(0),
            Kind::File,
            Permissions::from_octal(permissions).unwrap(),
            UserIdentifier::new(user),
            GroupIdentifier::new(group),
        )
    }

    #[test]
    fn only_root_may_have_written_the_configuration_file() {
        assert!(is_written_by_root_only(&statistics(0, 0, 0o644)));
        assert!(is_written_by_root_only(&statistics(0, 0, 0o600)));
        // The group may write only when it is root's group.
        assert!(is_written_by_root_only(&statistics(0, 0, 0o664)));
        assert!(!is_written_by_root_only(&statistics(0, 0, 0o646)));
        assert!(!is_written_by_root_only(&statistics(0, 1000, 0o664)));
        // Not owned by root.
        assert!(!is_written_by_root_only(&statistics(1000, 0, 0o644)));
    }
}
