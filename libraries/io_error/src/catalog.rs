// Stable Xila IDs are independent of any platform's numeric errno values.
// Keep zero for success and reserve retired IDs. Bands: 01 common, 02 storage,
// 03 device/privilege, 04 transport, 05 resolver, 06 future, 07 native ABI only.
define_kinds! {
    /// An argument is not valid.
    InvalidArgument = 0x0101 => EINVAL, InvalidInput;
    /// The data is not valid.
    InvalidData = 0x0102 => EINVAL, InvalidData;
    /// The caller has no permission.
    PermissionDenied = 0x0103 => EACCES, PermissionDenied;
    /// The operation is not permitted for this caller.
    OperationNotPermitted = 0x0104 => EPERM, PermissionDenied;
    /// An input or output failure occurred.
    InputOutput = 0x0105 => EIO, Other;
    /// The system has no memory left.
    OutOfMemory = 0x0106 => ENOMEM, OutOfMemory;
    /// The operation would block. Try again later.
    WouldBlock = 0x0107 => EAGAIN, Other;
    /// The resource is busy.
    ResourceBusy = 0x0108 => EBUSY, Other;
    /// The operation was interrupted.
    Interrupted = 0x0109 => EINTR, Interrupted;
    /// The operation timed out.
    TimedOut = 0x010A => ETIMEDOUT, TimedOut;
    /// The operation is not supported.
    Unsupported = 0x010B => ENOTSUP, Unsupported;
    /// A value is too large for its data type.
    Overflow = 0x010C => EOVERFLOW, Other;
    /// A write accepted zero bytes.
    WriteZero = 0x010D => EIO, WriteZero;
    /// No buffer space is available.
    NoBuffers = 0x010E => ENOBUFS, Other;
    /// The object does not exist.
    NotFound = 0x010F => ENOENT, NotFound;
    /// The object exists.
    AlreadyExists = 0x0110 => EEXIST, AlreadyExists;
    /// The flags are not valid.
    InvalidFlags = 0x0111 => EINVAL, InvalidInput;
    /// The object is in a state that does not allow the operation.
    InvalidState = 0x0112 => EINVAL, InvalidInput;
    /// The operation is not implemented.
    NotImplemented = 0x0113 => ENOSYS, Unsupported;
    /// The executable format is not valid.
    ExecFormat = 0x0114 => ENOEXEC, InvalidData;
    /// There is no child task.
    NoChild = 0x0115 => ECHILD, Other;
    /// The argument list is too long.
    ArgumentListTooLong = 0x0116 => E2BIG, InvalidInput;
    /// The operation would cause a deadlock.
    Deadlock = 0x0117 => EDEADLK, Other;
    /// The file descriptor is not valid.
    BadDescriptor = 0x0201 => EBADF, Other;
    /// The path is not valid.
    InvalidPath = 0x0202 => EINVAL, InvalidInput;
    /// A directory in the path does not exist.
    MissingPathComponent = 0x0203 => ENOENT, NotFound;
    /// The last entry of the path does not exist.
    MissingFinalEntry = 0x0204 => ENOENT, NotFound;
    /// A name or path is too long.
    NameTooLong = 0x0205 => ENAMETOOLONG, Other;
    /// The path has too many symbolic links.
    SymlinkLoop = 0x0206 => ELOOP, Other;
    /// The entry is not a directory.
    NotADirectory = 0x0207 => ENOTDIR, Other;
    /// The entry is a directory.
    IsADirectory = 0x0208 => EISDIR, Other;
    /// The directory is not empty.
    DirectoryNotEmpty = 0x0209 => ENOTEMPTY, Other;
    /// The storage has no space left.
    NoSpace = 0x020A => ENOSPC, Other;
    /// The file is too large.
    FileTooLarge = 0x020B => EFBIG, Other;
    /// The task has too many open files.
    ProcessFileLimit = 0x020C => EMFILE, Other;
    /// The system has too many open files.
    SystemFileLimit = 0x020D => ENFILE, Other;
    /// The operation crosses file systems.
    CrossDevice = 0x020E => EXDEV, Other;
    /// The path would leave the root directory.
    PathEscapesRoot = 0x020F => EACCES, PermissionDenied;
    /// The stored data is corrupt.
    CorruptData = 0x0210 => EIO, InvalidData;
    /// The attribute does not exist.
    MissingAttribute = 0x0211 => ENODATA, NotFound;
    /// The handle is stale.
    StaleHandle = 0x0212 => ESTALE, Other;
    /// The file system is read-only.
    ReadOnlyFileSystem = 0x0213 => EROFS, PermissionDenied;
    /// The seek is not valid.
    InvalidSeek = 0x0214 => ESPIPE, InvalidInput;
    /// The device does not exist or is unavailable.
    DeviceUnavailable = 0x0301 => ENODEV, Other;
    /// The task does not exist.
    NoSuchTask = 0x0302 => ESRCH, Other;
    /// The control command does not apply to this object.
    InappropriateIoControl = 0x0303 => ENOTTY, Other;
    /// The peer refused the connection.
    ConnectionRefused = 0x0401 => ECONNREFUSED, ConnectionRefused;
    /// The peer reset the connection.
    ConnectionReset = 0x0402 => ECONNRESET, ConnectionReset;
    /// The connection was aborted.
    ConnectionAborted = 0x0403 => ECONNABORTED, ConnectionAborted;
    /// The socket is not connected.
    NotConnected = 0x0404 => ENOTCONN, NotConnected;
    /// The socket is already connected.
    AlreadyConnected = 0x0405 => EISCONN, Other;
    /// The address is in use.
    AddressInUse = 0x0406 => EADDRINUSE, AddrInUse;
    /// The address is not available.
    AddressNotAvailable = 0x0407 => EADDRNOTAVAIL, AddrNotAvailable;
    /// A destination address is required.
    DestinationRequired = 0x0408 => EDESTADDRREQ, InvalidInput;
    /// The host is unreachable.
    HostUnreachable = 0x0409 => EHOSTUNREACH, Other;
    /// The network is unreachable.
    NetworkUnreachable = 0x040A => ENETUNREACH, Other;
    /// The network is down.
    NetworkDown = 0x040B => ENETDOWN, Other;
    /// The pipe or connection is broken.
    BrokenPipe = 0x040C => EPIPE, BrokenPipe;
    /// The message is too large.
    MessageTooLarge = 0x040D => EMSGSIZE, Other;
    /// A datagram was truncated.
    DatagramTruncated = 0x040E => EMSGSIZE, Other;
    /// The socket does not support the operation.
    SocketOperationUnsupported = 0x040F => EOPNOTSUPP, Unsupported;
    /// The protocol is not supported.
    ProtocolUnsupported = 0x0410 => EPROTONOSUPPORT, Unsupported;
    /// The address family is not supported.
    AddressFamilyUnsupported = 0x0411 => EAFNOSUPPORT, Unsupported;
    /// The operation is in progress.
    InProgress = 0x0412 => EINPROGRESS, Other;
    /// An operation is already in progress.
    AlreadyInProgress = 0x0413 => EALREADY, Other;
    /// A protocol error occurred.
    ProtocolError = 0x0414 => EPROTO, InvalidData;
    /// The descriptor is not a socket.
    NotASocket = 0x0415 => ENOTSOCK, Other;
    /// The DNS name is not valid.
    InvalidDnsName = 0x0501 => EINVAL, InvalidInput;
    /// The DNS query is not supported.
    UnsupportedDnsQuery = 0x0502 => ENOTSUP, Unsupported;
    /// The name has no answer.
    NameNotResolved = 0x0503 => ENOENT, NotFound;
    /// The resolver failed. Try again later.
    ResolverTemporaryFailure = 0x0504 => EAGAIN, Other;
    /// The resolver failed permanently.
    ResolverFailure = 0x0505 => EIO, Other;
}
