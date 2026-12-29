//! The service file: its format, its checks and how it is read.

use crate::MAXIMUM_FILE_SIZE;
use alloc::{string::String, vec, vec::Vec};
use executable::NetworkRights;
use file_system::{AccessFlags, Kind, Path};
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

/// When the supervisor starts a service again after it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    /// Never: the service runs one time for each boot.
    Never,
    /// When the service ended with a status other than zero or did not start.
    OnFailure,
    /// Every time the service ended.
    Always,
}

/// One service, as its file describes it. The README of the crate describes
/// the file format.
#[derive(Debug, PartialEq, Eq)]
pub struct Service {
    pub executable: String,
    pub arguments: Vec<String>,
    pub restart: Restart,
    pub network: NetworkRights,
}

/// The file as written.
#[derive(miniserde::Deserialize)]
struct ServiceFile {
    executable: String,
    arguments: Option<Vec<String>>,
    restart: Option<String>,
    network: Option<Vec<String>>,
}

impl Service {
    /// Parse the JSON body of a service file. Return `None` when the body is
    /// not a valid service.
    pub fn from_json(text: &str) -> Option<Self> {
        if !shared::json::has_supported_nesting(text) {
            return None;
        }
        let file: ServiceFile = miniserde::json::from_str(text).ok()?;
        let path = Path::new(&file.executable);
        if !path.is_absolute() || !path.is_valid() {
            return None;
        }
        let restart = match file.restart.as_deref() {
            None | Some("on_failure") => Restart::OnFailure,
            Some("never") => Restart::Never,
            Some("always") => Restart::Always,
            Some(_) => return None,
        };
        let mut network = NetworkRights::NONE;
        for right in file.network.iter().flatten() {
            network |= match right.as_str() {
                "connect" => NetworkRights::CONNECT,
                "listen" => NetworkRights::LISTEN,
                "resolve" => NetworkRights::RESOLVE,
                _ => return None,
            };
        }
        Some(Self {
            executable: file.executable,
            arguments: file.arguments.unwrap_or_default(),
            restart,
            network,
        })
    }

    /// Read the service file at `path`.
    ///
    /// Fail with `PermissionDenied` when the file is not a regular file written
    /// by root only, `FileTooLarge` when it is larger than
    /// [`MAXIMUM_FILE_SIZE`], and `InvalidData` when its body is not a valid
    /// service.
    pub async fn read(
        virtual_file_system: &VirtualFileSystem,
        task: TaskIdentifier,
        path: &Path,
    ) -> io_error::Result<Self> {
        let mut file =
            File::open(virtual_file_system, task, path, AccessFlags::Read.into()).await?;

        let result = async {
            let statistics = file.get_statistics().await?;
            if statistics.kind != Kind::File || !statistics.is_written_by_root_only() {
                return Err(io_error::Kind::PermissionDenied);
            }
            // One byte more than the limit tells a full file from a larger one.
            // The buffer is on the heap only for the duration of the read.
            let mut contents = vec![0u8; MAXIMUM_FILE_SIZE + 1];
            let mut length = 0;
            while length < contents.len() {
                let received = file.read(&mut contents[length..]).await?;
                if received == 0 {
                    break;
                }
                length += received;
            }
            if length > MAXIMUM_FILE_SIZE {
                return Err(io_error::Kind::FileTooLarge);
            }
            core::str::from_utf8(&contents[..length])
                .ok()
                .and_then(Self::from_json)
                .ok_or(io_error::Kind::InvalidData)
        }
        .await;

        let closed = file.close(virtual_file_system).await;
        result.and_then(|service| closed.map(|()| service))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn every_key_is_read_and_unknown_keys_are_ignored() {
        let minimal = Service::from_json(r#"{"executable":"/a/b"}"#).unwrap();
        assert_eq!(minimal.executable, "/a/b".to_string());
        assert!(minimal.arguments.is_empty() && minimal.network == NetworkRights::NONE);
        assert_eq!(minimal.restart, Restart::OnFailure);
        let service = Service::from_json(
            r#"{"executable":"/a","arguments":["-v"],"restart":"never",
                "network":["connect","resolve"],"description":"unused"}"#,
        )
        .unwrap();
        assert_eq!(service.arguments, ["-v"]);
        assert_eq!(service.restart, Restart::Never);
        let rights = NetworkRights::CONNECT | NetworkRights::RESOLVE;
        assert_eq!(service.network, rights);
    }

    #[test]
    fn each_network_right_has_its_name() {
        for (name, right) in [
            ("connect", NetworkRights::CONNECT),
            ("listen", NetworkRights::LISTEN),
            ("resolve", NetworkRights::RESOLVE),
        ] {
            let text = alloc::format!(r#"{{"executable":"/a","network":["{name}"]}}"#);
            assert_eq!(Service::from_json(&text).unwrap().network, right, "{name}");
        }
    }

    #[test]
    fn invalid_files_are_refused() {
        for text in [
            "",
            "{}",
            r#"{"executable":"relative"}"#,
            r#"{"executable":""}"#,
            r#"{"executable":"/a","restart":"sometimes"}"#,
            r#"{"executable":"/a","network":["everything"]}"#,
            r#"{"executable":"/a","arguments":[["nested"]]}"#,
            r#"{"executable":"/a","arguments":"-v"}"#,
        ] {
            assert_eq!(Service::from_json(text), None, "{text}");
        }
    }
}
