//! The multicast DNS configuration: `/configuration/system/multicast_dns.json`,
//! with the defaults used when the file is absent.
//!
//! The file is a JSON object with two optional keys:
//!
//! ```json
//! {
//!   "enabled": true,
//!   "host_name": "kitchen-display"
//! }
//! ```
//!
//! `enabled` switches the responder on or off at run time. The default is
//! `true`: a firmware that compiles the `multicast_dns` feature in answers
//! queries unless the file says `false`. `host_name` is one label of at most
//! 63 bytes: ASCII letters, digits and hyphens, with a letter or a digit at
//! each end. The responder advertises it as `<host_name>.local`. Without it,
//! the name is `xila-` and six hexadecimal digits of the interface hardware
//! address. Unknown keys, such as `$schema`, are ignored.

use alloc::string::String;
use miniserde::Deserialize;
use task::TaskIdentifier;
use virtual_file_system::VirtualFileSystem;

/// The longest host name label: the DNS limit.
pub(crate) const MAXIMUM_HOST_NAME_LENGTH: usize = 63;

/// The longest configuration file read, in bytes.
pub(crate) const MAXIMUM_CONFIGURATION_SIZE: usize = 512;

/// The path of the configuration file. The service reads it only when root
/// owns it and no other user can write it, like `sntp.json`.
pub(crate) const CONFIGURATION_PATH: &str = "/configuration/system/multicast_dns.json";

/// The parsed configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Configuration {
    /// Whether the responder runs.
    pub enabled: bool,
    /// The host name label, or `None` for the default name.
    pub host_name: Option<String>,
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            enabled: true,
            host_name: None,
        }
    }
}

#[derive(Deserialize)]
struct ConfigurationFile {
    enabled: Option<bool>,
    host_name: Option<String>,
}

/// Why a configuration file was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConfigurationError {
    /// Not a JSON object with the expected value types.
    Syntax,
    /// A host name that is not one valid label.
    InvalidHostName,
}

/// Whether `label` is a valid host name label (RFC 1123).
pub(crate) fn is_valid_host_name(label: &str) -> bool {
    let bytes = label.as_bytes();
    let (Some(first), Some(last)) = (bytes.first(), bytes.last()) else {
        return false;
    };
    bytes.len() <= MAXIMUM_HOST_NAME_LENGTH
        && first.is_ascii_alphanumeric()
        && last.is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
}

/// Parse a configuration file body.
pub(crate) fn parse(text: &str) -> Result<Configuration, ConfigurationError> {
    if !shared::json::has_supported_nesting(text) {
        return Err(ConfigurationError::Syntax);
    }
    let file: ConfigurationFile =
        miniserde::json::from_str(text).map_err(|_| ConfigurationError::Syntax)?;
    if let Some(name) = &file.host_name
        && !is_valid_host_name(name)
    {
        return Err(ConfigurationError::InvalidHostName);
    }
    Ok(Configuration {
        enabled: file.enabled.unwrap_or(true),
        host_name: file.host_name,
    })
}

/// Use the defaults when the file is absent. Disable the responder when the
/// file cannot be read or parsed.
pub(crate) async fn load(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> Configuration {
    const DISABLED: Configuration = Configuration {
        enabled: false,
        host_name: None,
    };

    match crate::configuration_file::read_text(
        virtual_file_system,
        task,
        CONFIGURATION_PATH,
        MAXIMUM_CONFIGURATION_SIZE,
    )
    .await
    {
        Ok(None) => Configuration::default(),
        Ok(Some(text)) => parse(&text).unwrap_or_else(|error| {
            log::warning!(
                "multicast DNS: {CONFIGURATION_PATH} rejected ({error:?}); disabling the responder"
            );
            DISABLED
        }),
        Err(error) => {
            log::warning!(
                "multicast DNS: cannot read {CONFIGURATION_PATH} ({error}); disabling the responder"
            );
            DISABLED
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn an_empty_object_gives_the_defaults() {
        assert_eq!(parse("{}").unwrap(), Configuration::default());
        assert_eq!(
            parse(r#"{"$schema": "https://example.invalid/schema.json"}"#).unwrap(),
            Configuration::default()
        );
    }

    #[test]
    fn the_switch_and_the_name_are_read() {
        assert_eq!(
            parse(r#"{"enabled": false, "host_name": "Kitchen-2"}"#).unwrap(),
            Configuration {
                enabled: false,
                host_name: Some("Kitchen-2".to_string())
            }
        );
    }

    #[test]
    fn invalid_files_are_rejected() {
        assert_eq!(parse("nope"), Err(ConfigurationError::Syntax));
        assert_eq!(
            parse(r#"{"enabled": "yes"}"#),
            Err(ConfigurationError::Syntax)
        );
        for name in ["", "-a", "a-", "a.b", "a b", "é", "a_b", &"a".repeat(64)] {
            assert!(!is_valid_host_name(name), "{name:?}");
            assert_eq!(
                parse(&alloc::format!(r#"{{"host_name": "{name}"}}"#)),
                Err(ConfigurationError::InvalidHostName)
            );
        }
        assert!(is_valid_host_name(&"a".repeat(63)));
        assert!(is_valid_host_name("a"));
    }
}
