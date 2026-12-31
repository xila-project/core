//! First installation of a device: when the storage permits a first account.

use crate::{
    Context, GROUP_FOLDER_PATH, Result, is_account_home, is_group_record, read_names, read_record,
};
use alloc::vec::Vec;
use file_system::Path;

/// Marker that permits the first account on a storage that holds other files.
/// An image and a reset of the accounts write it. The creation of the first
/// account removes it, and the start when an account exists.
pub const SEED_PENDING_PATH: &str = "/system/accounts/.seed-pending";
/// Exact content of the marker, including the final newline.
pub const SEED_PENDING_CONTENT: &[u8] = b"xila-seed-v1\n";

/// Whether a storage without an account record permits a first account.
///
/// It does when the seed marker is present, or when no trace of an account
/// exists (decision record 0445): no group record, and no home other than the
/// home of root and the homes of services. A lost directory of accounts thus
/// does not make a device look new. A marker with another content counts as no
/// marker.
pub(crate) async fn permits_first_account(context: &Context<'_>) -> Result<bool> {
    let mut content = Vec::new();
    match read_record(context, Path::from_str(SEED_PENDING_PATH), &mut content).await {
        Ok(()) if content == SEED_PENDING_CONTENT => return Ok(true),
        Ok(()) | Err(io_error::Kind::NotFound | io_error::Kind::FileTooLarge) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(read_names(context, GROUP_FOLDER_PATH, is_group_record)
        .await?
        .is_empty()
        && read_names(context, Path::USERS.as_str(), is_account_home)
            .await?
            .is_empty())
}
