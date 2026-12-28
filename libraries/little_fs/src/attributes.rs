use core::{ffi::CStr, fmt::Debug};

use alloc::ffi::CString;

use file_system::{AttributeFlags, Attributes, Inode, Kind, Permissions, Time};
use io_error::Result;
use users::{GroupIdentifier, UserIdentifier};

use crate::{error::convert_result, littlefs};

/// `LFS_BLOCK_NULL` from lfs.c is `((lfs_block_t)-1)`; it is defined in the C
/// source and not in the header, so the generated bindings do not export it.
/// Assigning it to a cache block empties that cache.
const BLOCK_NULL: littlefs::lfs_block_t = u32::MAX;

/// The version of the stored attributes that this code writes.
const VERSION: u8 = 1;

/// Empty the read cache. A failed device read leaves the failed block's key in
/// the cache with stale bytes, and a later lookup can then be served from it
/// (for example the older twin of a metadata pair, which can show an entry
/// without its attributes), so after an I/O error every probe of the on-disk
/// state must start from an empty cache.
pub(crate) fn drop_read_cache(file_system: &mut littlefs::lfs_t) {
    file_system.rcache.block = BLOCK_NULL;
}

/// Empty the read cache of an open file. LittleFS reads the data of a file
/// through the cache of that file, and a failed read leaves the key of the
/// failed block in it with stale bytes: a retried read at the same position
/// would return them.
pub(crate) fn drop_file_cache(file: &mut littlefs::lfs_file_t) {
    file.cache.block = BLOCK_NULL;
}

/// True when the entry exists but carries no Xila attributes: the signature of
/// an entry whose creation was interrupted between the entry commit and the
/// attribute commit. The read cache is emptied first, because a stale cache
/// left by a failed read can serve an older twin of a metadata pair and report
/// an existing entry as attribute-less. An entry that has attributes is never
/// one a create call half-created, and an unreadable device reports neither,
/// which leaves the entry in place for the caller to handle.
pub(crate) fn entry_is_attribute_less(file_system: &mut littlefs::lfs_t, path: &CString) -> bool {
    // Local drop, kept because the probe runs inside a create call whose own
    // error return may not be an I/O error: the operation-level drop would not
    // fire, and the cleanup remove right after must not read stale bytes.
    drop_read_cache(file_system);
    let mut buffer = InternalAttributes::new();
    unsafe {
        matches!(
            convert_result(littlefs::lfs_getattr(
                file_system,
                path.as_ptr(),
                InternalAttributes::IDENTIFIER,
                &mut buffer as *mut _ as *mut _,
                size_of::<InternalAttributes>() as u32,
            )),
            Err(io_error::Kind::MissingAttribute)
        )
    }
}

/// The stored attributes of an entry. The stored record is the memory of this
/// structure: 48 bytes without padding, with little-endian integers.
///
/// A later version can add fields after these bytes. It cannot change these
/// bytes. This code reads the known part, and a write drops the added fields.
#[derive(Clone)]
#[repr(C)]
pub(crate) struct InternalAttributes {
    pub inode: Inode,
    pub creation: Time,
    pub modification: Time,
    pub access: Time,
    pub status: Time,
    pub user: UserIdentifier,
    pub group: GroupIdentifier,
    pub permissions: Permissions,
    /// The byte of a [`Kind`]. Storage can hold any value: read it with
    /// [`InternalAttributes::kind`].
    pub kind: u8,
    /// Zero is not a version.
    version: u8,
}

const _: () = assert!(cfg!(target_endian = "little"));
const _: () = assert!(size_of::<InternalAttributes>() == 48);

impl Debug for InternalAttributes {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("InternalAttributes")
            .field("inode", &self.inode)
            //.field("creation", &self.creation)
            //.field("modification", &self.modification)
            //.field("access", &self.access)
            //.field("status", &self.status)
            .field("user", &self.user)
            .field("group", &self.group)
            .field("permissions", &self.permissions)
            .field("kind", &self.kind)
            .finish()
    }
}

impl InternalAttributes {
    pub(crate) const IDENTIFIER: u8 = 1;

    pub(crate) const PERSISTED_ATTRIBUTE_FLAGS: AttributeFlags = AttributeFlags::all()
        .difference(AttributeFlags::Size)
        .difference(AttributeFlags::Links);

    /// Read the stored attributes of the entry at `path`.
    ///
    /// The bytes come from storage. These give [`io_error::Kind::CorruptData`]:
    /// a shorter attribute, a longer attribute of the present version, the
    /// version zero and an unknown kind.
    pub(crate) fn read(&mut self, file_system: &mut littlefs::lfs_t, path: &CStr) -> Result<()> {
        // `lfs_getattr` returns the stored size, also when it differs from the
        // size of the buffer: it truncates or fills the rest with zeroes.
        let size = convert_result(unsafe {
            littlefs::lfs_getattr(
                file_system,
                path.as_ptr(),
                Self::IDENTIFIER,
                (self as *mut Self).cast(),
                size_of::<Self>() as u32,
            )
        })?;
        let size = size as usize;
        if size < size_of::<Self>() || (size > size_of::<Self>() && self.version <= VERSION) {
            return Err(io_error::Kind::CorruptData);
        }
        self.drop_later_version();
        self.kind().map(drop)
    }

    /// The 48 bytes that storage holds for these attributes.
    pub(crate) fn as_bytes(&self) -> &[u8] {
        // SAFETY: the structure is `repr(C)`, has no padding (see the size
        // assertion) and all its fields are plain integers.
        unsafe { core::slice::from_raw_parts((self as *const Self).cast(), size_of::<Self>()) }
    }

    /// A write stores the known fields only, so it must not state a later
    /// version. Call this after each load from storage.
    pub(crate) fn drop_later_version(&mut self) {
        self.version = self.version.min(VERSION);
    }

    /// The stored kind, or [`io_error::Kind::CorruptData`] for an unknown byte
    /// or the version zero.
    pub(crate) fn kind(&self) -> Result<Kind> {
        // An open file reads the stored bytes into the buffer of its handle
        // without a check, so each use of the byte converts it here.
        if self.version == 0 {
            return Err(io_error::Kind::CorruptData);
        }
        Ok(match self.kind {
            value if value == Kind::File as u8 => Kind::File,
            value if value == Kind::Directory as u8 => Kind::Directory,
            value if value == Kind::BlockDevice as u8 => Kind::BlockDevice,
            value if value == Kind::CharacterDevice as u8 => Kind::CharacterDevice,
            value if value == Kind::Pipe as u8 => Kind::Pipe,
            value if value == Kind::Socket as u8 => Kind::Socket,
            value if value == Kind::SymbolicLink as u8 => Kind::SymbolicLink,
            _ => return Err(io_error::Kind::CorruptData),
        })
    }

    pub(crate) fn validate_attribute_mask(mask: AttributeFlags) -> Result<()> {
        if mask.difference(Self::PERSISTED_ATTRIBUTE_FLAGS).is_empty() {
            Ok(())
        } else {
            Err(io_error::Kind::Unsupported)
        }
    }

    /// Backend defaults: no owner rights, regular file kind, zero times and
    /// inode. The create path applies the caller's attribute mask on top.
    pub(crate) const fn new() -> Self {
        Self {
            inode: 0,
            creation: Time::new(0),
            modification: Time::new(0),
            access: Time::new(0),
            status: Time::new(0),
            user: UserIdentifier::ROOT,
            group: GroupIdentifier::ROOT,
            permissions: Permissions::NONE,
            kind: Kind::File as u8,
            version: VERSION,
        }
    }

    /// Build the stored attributes for a new entry: backend defaults with the
    /// fields selected by `attributes.get_mask()` applied on top. Used on the
    /// create path so the real owner, permissions and times are committed
    /// together with the entry instead of being rewritten afterwards.
    pub(crate) fn from_attributes(attributes: &Attributes) -> Self {
        let mut internal = Self::new();
        // Ignore the result: fields absent from the mask keep their defaults,
        // and the mask was already validated by the caller.
        let _ = internal.update_with_attributes(attributes);
        internal
    }

    pub(crate) fn update_attributes(&self, statistics: &mut Attributes) -> Result<()> {
        let requested = statistics.get_mask();
        let available = requested.intersection(Self::PERSISTED_ATTRIBUTE_FLAGS);
        *statistics = statistics.clone().set_mask(available);

        if let Some(inode) = statistics.get_mutable_inode() {
            *inode = self.inode;
        }

        if let Some(time) = statistics.get_mutable_access() {
            *time = self.access;
        }

        if let Some(time) = statistics.get_mutable_creation() {
            *time = self.creation;
        }

        if let Some(time) = statistics.get_mutable_modification() {
            *time = self.modification;
        }

        if let Some(time) = statistics.get_mutable_status() {
            *time = self.status;
        }

        if let Some(permissions) = statistics.get_mutable_permissions() {
            *permissions = self.permissions;
        }

        if let Some(user) = statistics.get_mutable_user() {
            *user = self.user;
        }

        if let Some(group) = statistics.get_mutable_group() {
            *group = self.group;
        }

        if let Some(kind) = statistics.get_mutable_kind() {
            *kind = self.kind()?;
        }

        Ok(())
    }

    pub(crate) fn update_with_attributes(&mut self, statistics: &Attributes) -> Result<()> {
        if let Some(inode) = statistics.get_inode() {
            self.inode = *inode;
        }

        if let Some(time) = statistics.get_access() {
            self.access = *time;
        }

        if let Some(time) = statistics.get_creation() {
            self.creation = *time;
        }

        if let Some(time) = statistics.get_modification() {
            self.modification = *time;
        }

        if let Some(time) = statistics.get_status() {
            self.status = *time;
        }

        if let Some(permissions) = statistics.get_permissions() {
            self.permissions = *permissions;
        }

        if let Some(user) = statistics.get_user() {
            self.user = *user;
        }

        if let Some(group) = statistics.get_group() {
            self.group = *group;
        }

        if let Some(kind) = statistics.get_kind() {
            self.kind = *kind as u8;
        }

        Ok(())
    }
}
