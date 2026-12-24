//! The user of each service (decision record 0410).
//!
//! The owner of the home of a service is its identity. Root creates the home in
//! `/users`, where only root can create, remove or give away an entry. So the
//! identity needs no other record, and it is free only when its home is removed.

use alloc::string::String;
use executable::{ExecutableContext, NetworkRights};
use file_system::{Kind, Path};
use io_error::Result;
use task::TaskIdentifier;
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::Directory;

const HOMES: &str = "/users/";
/// The name of an account has no period, so it cannot start like this.
const NAME_PREFIX: &str = "service.";

/// The home of the service in the file `name` of [`crate::DIRECTORY`].
///
/// The part before the last period of `<package>.<service>.json` names the
/// package, so the services of one package have one home and one user. The
/// service `<service>.json` has its own. Return `None` if `name` is not the
/// name of a service file.
pub fn home(name: &str) -> Option<String> {
    let name = name.strip_suffix(".json")?;
    let package = name.rsplit_once('.').map_or(name, |(package, _)| package);
    if package.is_empty() {
        return None;
    }
    let home = [HOMES, NAME_PREFIX, package].concat();
    users::is_valid_user_home(&home).then_some(home)
}

/// Register the user of the service in the file `name` and return it. The first
/// start creates the home with a new identifier.
pub(crate) async fn resolve(
    context: &ExecutableContext,
    task: TaskIdentifier,
    name: &str,
    network: NetworkRights,
) -> Result<UserIdentifier> {
    let virtual_file_system = context.virtual_file_system;
    let home = home(name).ok_or(io_error::Kind::InvalidPath)?;
    let path = Path::new(&home);
    let user = match virtual_file_system
        .get_link_statistics_for_task(task, &path)
        .await
    {
        Ok(statistics) if statistics.kind == Kind::Directory && statistics.user.is_service() => {
            statistics.user
        }
        Ok(_) => return Err(io_error::Kind::PermissionDenied),
        // A power cut can leave a new directory without an owner.
        Err(io_error::Kind::NotFound | io_error::Kind::MissingAttribute) => {
            let user = new_identifier(context, task).await?;
            let group = GroupIdentifier::new(user.as_u16());
            virtual_file_system
                .recover_user_home(task, path, user, group)
                .await?;
            user
        }
        Err(error) => return Err(error),
    };
    let users = context.users_manager;
    users.register_service(user, &home[HOMES.len()..], &home)?;
    if network.contains(NetworkRights::CONNECT) {
        users.add_network_client(user)?;
    }
    Ok(user)
}

/// The identifier after the largest one that owns a home in `/users`.
async fn new_identifier(
    context: &ExecutableContext,
    task: TaskIdentifier,
) -> Result<UserIdentifier> {
    let virtual_file_system = context.virtual_file_system;
    let mut next = UserIdentifier::SERVICE_MINIMUM;
    let mut directory = Directory::open(virtual_file_system, task, Path::USERS).await?;
    let result = async {
        while let Some(entry) = directory.read().await? {
            let Some(path) = Path::USERS.append(&entry.name) else {
                continue;
            };
            match virtual_file_system
                .get_link_statistics_for_task(task, &path)
                .await
            {
                Ok(statistics) if statistics.user.is_service() && statistics.user >= next => {
                    next = statistics.user + 1;
                }
                Ok(_) | Err(io_error::Kind::NotFound | io_error::Kind::MissingAttribute) => {}
                // An owner that is not known can have the identifier.
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
    .await;
    let closed = directory.close(virtual_file_system).await;
    result.and(closed)?;
    if next.is_service() {
        Ok(next)
    } else {
        Err(io_error::Kind::NoSpace)
    }
}

#[cfg(test)]
mod tests {
    use super::home;

    #[test]
    fn the_services_of_a_package_share_a_home() {
        for (name, expected) in [
            ("sensor.json", Some("/users/service.sensor")),
            ("dev.example.a.b.json", Some("/users/service.dev.example.a")),
            ("dev.example.a.c.json", Some("/users/service.dev.example.a")),
            ("a/b.json", None),
            (".json", None),
            (".a.json", None),
            ("notes.txt", None),
        ] {
            assert_eq!(home(name).as_deref(), expected, "{name}");
        }
    }
}
