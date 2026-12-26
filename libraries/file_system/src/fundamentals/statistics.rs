use users::{GroupIdentifier, UserIdentifier};

use crate::{Attributes, Kind, Size, Time};

use super::{Inode, Permission, Permissions};

/// Statistics of a file.
///
/// This type contains information about a file, such as its size, inode, etc.
///
/// # Fields
///
/// * `Mount`: The identifier of the mount that has the entry, or 0 for an entry on no mount,
///   such as an unnamed pipe. It is stable while the file system is mounted. A later mount can
///   get the identifier of a file system that was unmounted.
/// * `Inode`: The inode of the file.
/// * `Links`: The number of hard links to the file.
/// * `Size`: The size of the file.
/// * `Last_access`: The last time the file was accessed.
/// * `Last_modification`: The last time the file was modified.
/// * `Last_status_change`: The last time the file's status was changed.
/// * `Type`: The type of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statistics {
    pub group: GroupIdentifier,
    pub user: UserIdentifier,
    pub inode: Inode,
    pub creation: Time,
    pub access: Time,
    pub modification: Time,
    pub status: Time,
    pub links: Size,
    pub permissions: Permissions,
    pub kind: Kind,
    // In the last byte of padding: a larger type grows each future with statistics.
    pub mount: u8,
    pub size: Size,
}

impl Statistics {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        inode: Inode,
        links: Size,
        size: Size,
        creation: Time,
        access: Time,
        modification: Time,
        status: Time,
        type_value: Kind,
        permissions: Permissions,
        user: UserIdentifier,
        group: GroupIdentifier,
    ) -> Self {
        Statistics {
            inode,
            links,
            size,
            creation,
            access,
            modification,
            status,
            kind: type_value,
            mount: 0,
            permissions,
            user,
            group,
        }
    }

    /// Build the statistics of an entry of the mount with the identifier `mount`.
    pub fn from_attributes(attributes: &Attributes, mount: u8) -> Option<Self> {
        // Backends without hard links report no link-count attribute. A
        // directory's size is also commonly undefined. Keep the aggregate
        // Statistics API usable by assigning conventional values to those
        // two nonessential fields.
        let links = attributes.get_links().copied().unwrap_or(1);
        let size = attributes.get_size().copied().unwrap_or(0);
        let mut statistics = Statistics::new(
            *attributes.get_inode()?,
            links,
            size,
            *attributes.get_creation()?,
            *attributes.get_access()?,
            *attributes.get_modification()?,
            *attributes.get_status()?,
            *attributes.get_kind()?,
            *attributes.get_permissions()?,
            *attributes.get_user()?,
            *attributes.get_group()?,
        );
        statistics.mount = mount;
        Some(statistics)
    }

    /// Whether only root can have written the entry: it belongs to root, others
    /// may not write it, and its group may only if the group is root's group.
    ///
    /// Root-owned configuration files and the programs that the system starts
    /// as root must pass this check. A group write bit of root's group gives no
    /// other account access, because account records and account commands cannot
    /// add another user to that group.
    pub fn is_written_by_root_only(&self) -> bool {
        self.user == UserIdentifier::ROOT
            && !self.permissions.get_others().contains(Permission::Write)
            && (self.group == GroupIdentifier::ROOT
                || !self.permissions.get_group().contains(Permission::Write))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_mount_identifier_uses_the_padding() {
        assert_eq!(size_of::<Statistics>(), 64);
    }

    #[test]
    fn only_root_may_have_written_the_entry() {
        assert!(statistics(0, 0, 0o644).is_written_by_root_only());
        assert!(statistics(0, 0, 0o600).is_written_by_root_only());
        // The group may write only when it is root's group.
        assert!(statistics(0, 0, 0o664).is_written_by_root_only());
        assert!(!statistics(0, 0, 0o646).is_written_by_root_only());
        assert!(!statistics(0, 1000, 0o664).is_written_by_root_only());
        // Not owned by root.
        assert!(!statistics(1000, 0, 0o644).is_written_by_root_only());
    }
}
