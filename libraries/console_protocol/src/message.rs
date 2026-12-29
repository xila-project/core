//! Messages and their binary layout.
//!
//! Integers are little-endian. A text or byte field is a two-byte length
//! followed by its bytes. Text fields are UTF-8.

use crate::{
    Error, FRAME_PREFIX, MAXIMUM_ARGUMENTS, MAXIMUM_DATA, MAXIMUM_PASSWORD, MAXIMUM_PATH,
    MAXIMUM_TEXT, MAXIMUM_USER_NAME,
};

/// Read, write and execute bits of the owner, the group and the other users.
const PERMISSION_BITS: u16 = 0o777;

/// Wire value of a [`Message::WriteBegin`] without a mode.
const NO_MODE: u16 = u16::MAX;

/// Kind of a file system entry, as Core's `file_system::Kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EntryKind {
    File = 0,
    Directory = 1,
    CharacterDevice = 2,
    BlockDevice = 3,
    Pipe = 4,
    Socket = 5,
    SymbolicLink = 6,
}

impl EntryKind {
    fn from_byte(byte: u8) -> Result<Self, Error> {
        Ok(match byte {
            0 => Self::File,
            1 => Self::Directory,
            2 => Self::CharacterDevice,
            3 => Self::BlockDevice,
            4 => Self::Pipe,
            5 => Self::Socket,
            6 => Self::SymbolicLink,
            _ => return Err(Error::InvalidMessage),
        })
    }
}

/// Reason of a [`Message::Failure`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FailureCode {
    /// The responder does not know the request, a value in it is not valid, or
    /// it came out of order.
    InvalidRequest = 0,
    /// The path does not exist.
    NotFound = 1,
    /// The session user may not do this operation.
    PermissionDenied = 2,
    /// The digest of the written bytes is not the expected one.
    DigestMismatch = 3,
    /// The written bytes are not the announced size.
    SizeMismatch = 4,
    /// A file system or execution error. The text gives the details. A code
    /// that this version does not know decodes to this value.
    Failed = 5,
    /// The responder refuses the sign-in: the user name or the password is not
    /// correct, the account cannot sign in, or there were too many attempts. The
    /// responder does not tell which one, because the difference shows the accounts.
    /// The user must wait before the next attempt.
    AuthenticationFailed = 6,
    /// The storage has no space for the request. Other causes of a file system
    /// error give [`FailureCode::Failed`].
    NoSpace = 7,
}

impl FailureCode {
    fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::InvalidRequest,
            1 => Self::NotFound,
            2 => Self::PermissionDenied,
            3 => Self::DigestMismatch,
            4 => Self::SizeMismatch,
            6 => Self::AuthenticationFailed,
            7 => Self::NoSpace,
            _ => Self::Failed,
        }
    }
}

/// What a session can do now. The responder checks the rights of each request:
/// this value only tells the host what to offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SessionState {
    /// Nobody signed in, and no account exists. The responder accepts
    /// [`Message::CreateFirstAccount`].
    AccountRequired = 0,
    /// Nobody signed in. The responder accepts [`Message::Authenticate`].
    SignInRequired = 1,
    /// A user signed in, but the board does not allow management sessions yet.
    /// The responder accepts [`Message::Describe`] and [`Message::Enable`].
    Disabled = 2,
    /// The user can read what the file permissions allow, but cannot write,
    /// remove or run.
    Unprivileged = 3,
    /// The user can also write, remove and run.
    Privileged = 4,
}

impl SessionState {
    fn from_byte(byte: u8) -> Result<Self, Error> {
        Ok(match byte {
            0 => Self::AccountRequired,
            1 => Self::SignInRequired,
            2 => Self::Disabled,
            3 => Self::Unprivileged,
            4 => Self::Privileged,
            _ => return Err(Error::InvalidMessage),
        })
    }
}

/// A password in a message. Its debug text does not show the password.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Password<'a>(pub &'a str);

impl Password<'_> {
    /// Whether a new account can have this password. The host checks it before
    /// [`Message::CreateFirstAccount`], and the responder checks it again.
    ///
    /// A login prompt cannot read a control character, and discards a line that
    /// starts with the prefix of a frame.
    pub fn is_valid_for_new_account(self) -> bool {
        (1..=MAXIMUM_PASSWORD).contains(&self.0.len())
            && !self.0.as_bytes().starts_with(FRAME_PREFIX)
            && !self.0.chars().any(char::is_control)
    }
}

impl core::fmt::Debug for Password<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("Password(..)")
    }
}

/// Hash algorithm of a digest in [`Message::WriteEnd`] or [`Message::DataEnd`].
///
/// Value `1` matches `libraries/code_store/src/digest.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum HashAlgorithm {
    Sha256 = 1,
}

impl HashAlgorithm {
    fn from_byte(byte: u8) -> Result<Self, Error> {
        match byte {
            1 => Ok(Self::Sha256),
            _ => Err(Error::InvalidMessage),
        }
    }
}

/// Services available to the invoking user in this session.
///
/// Control messages are always available and have no bit in this field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Services {
    pub file_transfer: bool,
    pub debugging: bool,
}

impl Services {
    const FILE_TRANSFER: u8 = 1 << 0;
    const DEBUGGING: u8 = 1 << 1;

    fn to_byte(self) -> u8 {
        (u8::from(self.file_transfer) * Self::FILE_TRANSFER)
            | (u8::from(self.debugging) * Self::DEBUGGING)
    }

    fn from_byte(byte: u8) -> Self {
        Self {
            file_transfer: byte & Self::FILE_TRANSFER != 0,
            debugging: byte & Self::DEBUGGING != 0,
        }
    }
}

/// One protocol message. Requests go from the host to the board; responses
/// go back. The host sends one request and waits for its responses before it
/// sends the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message<'a> {
    /// Start a session with the supported version range of the sender.
    /// Answer: [`Message::Welcome`], or [`Message::UnsupportedVersion`] when
    /// no version is common.
    Hello {
        minimum_version: u8,
        maximum_version: u8,
    },
    /// Describe a path. Answer: [`Message::FileStatistics`].
    Statistics { path: &'a str },
    /// List a directory. Answer: one [`Message::Entry`] for each entry, then [`Message::Done`].
    List { path: &'a str },
    /// Read a file. Answer: [`Message::Data`] frames, then [`Message::DataEnd`].
    Read { path: &'a str },
    /// Start to write a file of `size` bytes. Answer: [`Message::Done`].
    ///
    /// `mode` has the permission bits of the file, at most `0o777`. The responder
    /// selects them when `mode` is [`None`].
    WriteBegin {
        path: &'a str,
        size: u64,
        mode: Option<u16>,
    },
    /// Next bytes of the file. Answer: [`Message::Done`].
    WriteData { data: &'a [u8] },
    /// End the write and check the digest of the file. Answer: [`Message::Done`].
    WriteEnd {
        algorithm: HashAlgorithm,
        digest: [u8; 32],
    },
    /// Remove a file or an empty directory. Answer: [`Message::Done`].
    Remove { path: &'a str },
    /// Run an executable. `arguments` separates the arguments with NUL bytes.
    /// Answer: [`Message::Done`] when it starts, [`Message::Data`] for its output
    /// and error output, then [`Message::Exited`].
    Run { path: &'a str, arguments: &'a str },
    /// End the session. Answer: [`Message::Done`].
    End,
    /// Ask which board and firmware this is. Permitted before the sign-in.
    /// Answer: [`Message::Property`] frames, then [`Message::Done`].
    Describe,
    /// Sign in with an account. Answer: [`Message::Welcome`] with the new state.
    Authenticate {
        user_name: &'a str,
        password: Password<'a>,
    },
    /// Create the first account of the board, a member of the group `sudo`, and
    /// sign in with it. The responder refuses this when an account exists.
    /// Answer: [`Message::Welcome`] with the new state.
    CreateFirstAccount {
        user_name: &'a str,
        password: Password<'a>,
    },
    /// Allow management sessions on this board. Only for a member of the group
    /// `sudo`. Answer: [`Message::Welcome`] with the new state.
    Enable,

    /// Answer to [`Message::Hello`] and to each request that changes the state
    /// of the session.
    Welcome {
        version: u8,
        state: SessionState,
        maximum_data: u16,
        services: Services,
    },
    /// The request succeeded.
    Done,
    /// The request failed.
    Failure { code: FailureCode, text: &'a str },
    /// Answer to [`Message::Statistics`].
    FileStatistics { kind: EntryKind, size: u64 },
    /// One directory entry.
    Entry {
        kind: EntryKind,
        size: u64,
        name: &'a str,
    },
    /// Next bytes of a file that the host reads, or of the output of a program.
    Data { data: &'a [u8] },
    /// End of a file that the host reads, with its digest.
    DataEnd {
        algorithm: HashAlgorithm,
        digest: [u8; 32],
    },
    /// The executable started by [`Message::Run`] ended.
    ///
    /// `output_size` is the number of bytes in all [`Message::Data`] of the
    /// answer. It continues at 0 after `u32::MAX`. A host that received another
    /// number of bytes does not have the complete output.
    Exited { status: i32, output_size: u32 },
    /// Answer to [`Message::Hello`] when no protocol version is common.
    /// Carries the supported version range of the responder.
    UnsupportedVersion {
        minimum_version: u8,
        maximum_version: u8,
    },
    /// One property of the board, see [`crate::property`]. The host ignores an
    /// identifier that it does not know.
    Property { identifier: u8, value: &'a str },
    #[cfg(feature = "debugging")]
    DebugRequest(crate::debugging::Request<'a>),
    #[cfg(feature = "debugging")]
    DebugResponse(crate::debugging::Response<'a>),
}

mod kind {
    pub const HELLO: u8 = 0x01;
    pub const STATISTICS: u8 = 0x02;
    pub const LIST: u8 = 0x03;
    pub const READ: u8 = 0x04;
    pub const WRITE_BEGIN: u8 = 0x05;
    pub const WRITE_DATA: u8 = 0x06;
    pub const WRITE_END: u8 = 0x07;
    pub const REMOVE: u8 = 0x08;
    pub const RUN: u8 = 0x09;
    pub const END: u8 = 0x0A;
    pub const DESCRIBE: u8 = 0x0B;
    pub const AUTHENTICATE: u8 = 0x0C;
    pub const CREATE_FIRST_ACCOUNT: u8 = 0x0D;
    pub const ENABLE: u8 = 0x0E;
    pub const WELCOME: u8 = 0x81;
    pub const DONE: u8 = 0x82;
    pub const FAILURE: u8 = 0x83;
    pub const FILE_STATISTICS: u8 = 0x84;
    pub const ENTRY: u8 = 0x85;
    pub const DATA: u8 = 0x86;
    pub const DATA_END: u8 = 0x87;
    pub const EXITED: u8 = 0x88;
    pub const UNSUPPORTED_VERSION: u8 = 0x89;
    pub const PROPERTY: u8 = 0x8A;
    #[cfg(feature = "debugging")]
    pub const DEBUG_REQUEST: u8 = 0x40;
    #[cfg(feature = "debugging")]
    pub const DEBUG_RESPONSE: u8 = 0xC0;
}

pub(crate) struct Writer<'b> {
    buffer: &'b mut [u8],
    position: usize,
}

impl Writer<'_> {
    pub(crate) fn bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let end = self.position + bytes.len();
        self.buffer
            .get_mut(self.position..end)
            .ok_or(Error::TooLarge)?
            .copy_from_slice(bytes);
        self.position = end;
        Ok(())
    }

    pub(crate) fn field(&mut self, bytes: &[u8], limit: usize) -> Result<(), Error> {
        if bytes.len() > limit {
            return Err(Error::TooLarge);
        }
        self.bytes(&(bytes.len() as u16).to_le_bytes())?;
        self.bytes(bytes)
    }

    fn credentials(
        &mut self,
        kind: u8,
        user_name: &str,
        password: Password<'_>,
    ) -> Result<(), Error> {
        self.bytes(&[kind])?;
        self.field(user_name.as_bytes(), MAXIMUM_USER_NAME)?;
        self.field(password.0.as_bytes(), MAXIMUM_PASSWORD)
    }
}

pub(crate) struct Reader<'a> {
    buffer: &'a [u8],
}

impl<'a> Reader<'a> {
    #[cfg(feature = "debugging")]
    pub(crate) fn remaining(&mut self) -> &'a [u8] {
        core::mem::take(&mut self.buffer)
    }

    pub(crate) fn bytes(&mut self, length: usize) -> Result<&'a [u8], Error> {
        if self.buffer.len() < length {
            return Err(Error::InvalidMessage);
        }
        let (head, tail) = self.buffer.split_at(length);
        self.buffer = tail;
        Ok(head)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut array = [0; N];
        array.copy_from_slice(self.bytes(N)?);
        Ok(array)
    }

    pub(crate) fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.bytes(1)?[0])
    }

    pub(crate) fn field(&mut self, limit: usize) -> Result<&'a [u8], Error> {
        let length = usize::from(u16::from_le_bytes(self.array()?));
        if length > limit {
            return Err(Error::TooLarge);
        }
        self.bytes(length)
    }

    pub(crate) fn text(&mut self, limit: usize) -> Result<&'a str, Error> {
        core::str::from_utf8(self.field(limit)?).map_err(|_| Error::InvalidMessage)
    }

    fn credentials(&mut self) -> Result<(&'a str, Password<'a>), Error> {
        let user_name = self.text(MAXIMUM_USER_NAME)?;
        Ok((user_name, Password(self.text(MAXIMUM_PASSWORD)?)))
    }

    #[cfg(feature = "debugging")]
    pub(crate) fn boolean(&mut self) -> Result<bool, Error> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::InvalidMessage),
        }
    }
}

impl<'a> Message<'a> {
    /// Whether the host sends this message.
    pub fn is_request(&self) -> bool {
        #[cfg(feature = "debugging")]
        if matches!(self, Self::DebugRequest(_)) {
            return true;
        }

        matches!(
            self,
            Self::Hello { .. }
                | Self::Statistics { .. }
                | Self::List { .. }
                | Self::Read { .. }
                | Self::WriteBegin { .. }
                | Self::WriteData { .. }
                | Self::WriteEnd { .. }
                | Self::Remove { .. }
                | Self::Run { .. }
                | Self::End
                | Self::Describe
                | Self::Authenticate { .. }
                | Self::CreateFirstAccount { .. }
                | Self::Enable
        )
    }

    /// Write the kind byte and the body into `buffer`. Returns their length.
    pub fn encode(&self, buffer: &mut [u8]) -> Result<usize, Error> {
        let mut writer = Writer {
            buffer,
            position: 0,
        };
        match *self {
            Self::Hello {
                minimum_version,
                maximum_version,
            } => {
                if minimum_version > maximum_version {
                    return Err(Error::InvalidMessage);
                }
                writer.bytes(&[kind::HELLO, minimum_version, maximum_version])?;
            }
            Self::Statistics { path } => {
                writer.bytes(&[kind::STATISTICS])?;
                writer.field(path.as_bytes(), MAXIMUM_PATH)?;
            }
            Self::List { path } => {
                writer.bytes(&[kind::LIST])?;
                writer.field(path.as_bytes(), MAXIMUM_PATH)?;
            }
            Self::Read { path } => {
                writer.bytes(&[kind::READ])?;
                writer.field(path.as_bytes(), MAXIMUM_PATH)?;
            }
            Self::WriteBegin { path, size, mode } => {
                if mode.is_some_and(|mode| mode > PERMISSION_BITS) {
                    return Err(Error::InvalidMessage);
                }
                writer.bytes(&[kind::WRITE_BEGIN])?;
                writer.field(path.as_bytes(), MAXIMUM_PATH)?;
                writer.bytes(&size.to_le_bytes())?;
                writer.bytes(&mode.unwrap_or(NO_MODE).to_le_bytes())?;
            }
            Self::WriteData { data } => {
                writer.bytes(&[kind::WRITE_DATA])?;
                writer.field(data, MAXIMUM_DATA)?;
            }
            Self::WriteEnd { algorithm, digest } => {
                writer.bytes(&[kind::WRITE_END, algorithm as u8])?;
                writer.bytes(&digest)?;
            }
            Self::Remove { path } => {
                writer.bytes(&[kind::REMOVE])?;
                writer.field(path.as_bytes(), MAXIMUM_PATH)?;
            }
            Self::Run { path, arguments } => {
                writer.bytes(&[kind::RUN])?;
                writer.field(path.as_bytes(), MAXIMUM_PATH)?;
                writer.field(arguments.as_bytes(), MAXIMUM_ARGUMENTS)?;
            }
            Self::End => writer.bytes(&[kind::END])?,
            Self::Describe => writer.bytes(&[kind::DESCRIBE])?,
            Self::Authenticate {
                user_name,
                password,
            } => writer.credentials(kind::AUTHENTICATE, user_name, password)?,
            Self::CreateFirstAccount {
                user_name,
                password,
            } => writer.credentials(kind::CREATE_FIRST_ACCOUNT, user_name, password)?,
            Self::Enable => writer.bytes(&[kind::ENABLE])?,
            Self::Welcome {
                version,
                state,
                maximum_data,
                services,
            } => {
                writer.bytes(&[kind::WELCOME, version, state as u8])?;
                writer.bytes(&maximum_data.to_le_bytes())?;
                writer.bytes(&[services.to_byte()])?;
            }
            Self::Done => writer.bytes(&[kind::DONE])?,
            Self::Failure { code, text } => {
                writer.bytes(&[kind::FAILURE, code as u8])?;
                writer.field(text.as_bytes(), MAXIMUM_TEXT)?;
            }
            Self::FileStatistics { kind, size } => {
                writer.bytes(&[kind::FILE_STATISTICS, kind as u8])?;
                writer.bytes(&size.to_le_bytes())?;
            }
            Self::Entry { kind, size, name } => {
                writer.bytes(&[kind::ENTRY, kind as u8])?;
                writer.bytes(&size.to_le_bytes())?;
                writer.field(name.as_bytes(), MAXIMUM_TEXT)?;
            }
            Self::Data { data } => {
                writer.bytes(&[kind::DATA])?;
                writer.field(data, MAXIMUM_DATA)?;
            }
            Self::DataEnd { algorithm, digest } => {
                writer.bytes(&[kind::DATA_END, algorithm as u8])?;
                writer.bytes(&digest)?;
            }
            Self::Exited {
                status,
                output_size,
            } => {
                writer.bytes(&[kind::EXITED])?;
                writer.bytes(&status.to_le_bytes())?;
                writer.bytes(&output_size.to_le_bytes())?;
            }
            Self::UnsupportedVersion {
                minimum_version,
                maximum_version,
            } => {
                if minimum_version > maximum_version {
                    return Err(Error::InvalidMessage);
                }
                writer.bytes(&[kind::UNSUPPORTED_VERSION, minimum_version, maximum_version])?;
            }
            Self::Property { identifier, value } => {
                writer.bytes(&[kind::PROPERTY, identifier])?;
                writer.field(value.as_bytes(), MAXIMUM_TEXT)?;
            }
            #[cfg(feature = "debugging")]
            Self::DebugRequest(request) => {
                writer.bytes(&[kind::DEBUG_REQUEST])?;
                request.encode(&mut writer)?;
            }
            #[cfg(feature = "debugging")]
            Self::DebugResponse(response) => {
                writer.bytes(&[kind::DEBUG_RESPONSE])?;
                response.encode(&mut writer)?;
            }
        }
        Ok(writer.position)
    }

    /// Read a message from its kind byte and body. Every byte must belong to
    /// a field.
    pub fn decode(buffer: &'a [u8]) -> Result<Self, Error> {
        let mut reader = Reader { buffer };
        let message = match reader.byte()? {
            kind::HELLO => {
                let minimum_version = reader.byte()?;
                let maximum_version = reader.byte()?;
                if minimum_version > maximum_version {
                    return Err(Error::InvalidMessage);
                }
                Self::Hello {
                    minimum_version,
                    maximum_version,
                }
            }
            kind::STATISTICS => Self::Statistics {
                path: reader.text(MAXIMUM_PATH)?,
            },
            kind::LIST => Self::List {
                path: reader.text(MAXIMUM_PATH)?,
            },
            kind::READ => Self::Read {
                path: reader.text(MAXIMUM_PATH)?,
            },
            kind::WRITE_BEGIN => Self::WriteBegin {
                path: reader.text(MAXIMUM_PATH)?,
                size: u64::from_le_bytes(reader.array()?),
                mode: match u16::from_le_bytes(reader.array()?) {
                    NO_MODE => None,
                    mode if mode <= PERMISSION_BITS => Some(mode),
                    _ => return Err(Error::InvalidMessage),
                },
            },
            kind::WRITE_DATA => Self::WriteData {
                data: reader.field(MAXIMUM_DATA)?,
            },
            kind::WRITE_END => Self::WriteEnd {
                algorithm: HashAlgorithm::from_byte(reader.byte()?)?,
                digest: reader.array()?,
            },
            kind::REMOVE => Self::Remove {
                path: reader.text(MAXIMUM_PATH)?,
            },
            kind::RUN => Self::Run {
                path: reader.text(MAXIMUM_PATH)?,
                arguments: reader.text(MAXIMUM_ARGUMENTS)?,
            },
            kind::END => Self::End,
            kind::DESCRIBE => Self::Describe,
            kind::AUTHENTICATE => {
                let (user_name, password) = reader.credentials()?;
                Self::Authenticate {
                    user_name,
                    password,
                }
            }
            kind::CREATE_FIRST_ACCOUNT => {
                let (user_name, password) = reader.credentials()?;
                Self::CreateFirstAccount {
                    user_name,
                    password,
                }
            }
            kind::ENABLE => Self::Enable,
            kind::WELCOME => Self::Welcome {
                version: reader.byte()?,
                state: SessionState::from_byte(reader.byte()?)?,
                maximum_data: u16::from_le_bytes(reader.array()?),
                services: Services::from_byte(reader.byte()?),
            },
            kind::DONE => Self::Done,
            kind::FAILURE => Self::Failure {
                code: FailureCode::from_byte(reader.byte()?),
                text: reader.text(MAXIMUM_TEXT)?,
            },
            kind::FILE_STATISTICS => Self::FileStatistics {
                kind: EntryKind::from_byte(reader.byte()?)?,
                size: u64::from_le_bytes(reader.array()?),
            },
            kind::ENTRY => Self::Entry {
                kind: EntryKind::from_byte(reader.byte()?)?,
                size: u64::from_le_bytes(reader.array()?),
                name: reader.text(MAXIMUM_TEXT)?,
            },
            kind::DATA => Self::Data {
                data: reader.field(MAXIMUM_DATA)?,
            },
            kind::DATA_END => Self::DataEnd {
                algorithm: HashAlgorithm::from_byte(reader.byte()?)?,
                digest: reader.array()?,
            },
            kind::EXITED => Self::Exited {
                status: i32::from_le_bytes(reader.array()?),
                output_size: u32::from_le_bytes(reader.array()?),
            },
            kind::UNSUPPORTED_VERSION => {
                let minimum_version = reader.byte()?;
                let maximum_version = reader.byte()?;
                if minimum_version > maximum_version {
                    return Err(Error::InvalidMessage);
                }
                Self::UnsupportedVersion {
                    minimum_version,
                    maximum_version,
                }
            }
            kind::PROPERTY => Self::Property {
                identifier: reader.byte()?,
                value: reader.text(MAXIMUM_TEXT)?,
            },
            #[cfg(feature = "debugging")]
            kind::DEBUG_REQUEST => {
                Self::DebugRequest(crate::debugging::Request::decode(&mut reader)?)
            }
            #[cfg(feature = "debugging")]
            kind::DEBUG_RESPONSE => {
                Self::DebugResponse(crate::debugging::Response::decode(&mut reader)?)
            }
            _ => return Err(Error::InvalidMessage),
        };
        if !reader.buffer.is_empty() {
            return Err(Error::InvalidMessage);
        }
        Ok(message)
    }
}
