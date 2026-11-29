//! Symbolic errno values. Numeric constants belong to the target libc.

/// POSIX-style errno names, including common extensions. The variants carry
/// no target errno numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[allow(
    clippy::upper_case_acronyms,
    reason = "spell errno symbols as in libc headers"
)]
pub enum PosixErrno {
    /// `E2BIG`: The argument list is too long.
    E2BIG,
    /// `EACCES`: The caller has no permission.
    EACCES,
    /// `EADDRINUSE`: The address is in use.
    EADDRINUSE,
    /// `EADDRNOTAVAIL`: The address is not available.
    EADDRNOTAVAIL,
    /// `EAFNOSUPPORT`: The address family is not supported.
    EAFNOSUPPORT,
    /// `EAGAIN`: The operation would block. Try again later.
    EAGAIN,
    /// `EALREADY`: A connection attempt is already in progress.
    EALREADY,
    /// `EBADF`: The file descriptor is not valid.
    EBADF,
    /// `EBUSY`: The resource is busy.
    EBUSY,
    /// `ECHILD`: There is no child task.
    ECHILD,
    /// `ECONNABORTED`: The connection was aborted.
    ECONNABORTED,
    /// `ECONNREFUSED`: The peer refused the connection.
    ECONNREFUSED,
    /// `ECONNRESET`: The peer reset the connection.
    ECONNRESET,
    /// `EDEADLK`: The operation would cause a deadlock.
    EDEADLK,
    /// `EDESTADDRREQ`: A destination address is required.
    EDESTADDRREQ,
    /// `EEXIST`: The entry exists.
    EEXIST,
    /// `EFBIG`: The file is too large.
    EFBIG,
    /// `EHOSTUNREACH`: The host is unreachable.
    EHOSTUNREACH,
    /// `EINPROGRESS`: The operation is in progress.
    EINPROGRESS,
    /// `EINTR`: The operation was interrupted.
    EINTR,
    /// `EINVAL`: An argument is not valid.
    EINVAL,
    /// `EIO`: An input or output failure occurred.
    EIO,
    /// `EISCONN`: The socket is already connected.
    EISCONN,
    /// `EISDIR`: The entry is a directory.
    EISDIR,
    /// `ELOOP`: The path has too many symbolic links.
    ELOOP,
    /// `EMFILE`: The task has too many open files.
    EMFILE,
    /// `EMSGSIZE`: The message is too large.
    EMSGSIZE,
    /// `ENAMETOOLONG`: The name is too long.
    ENAMETOOLONG,
    /// `ENETDOWN`: The network is down.
    ENETDOWN,
    /// `ENETUNREACH`: The network is unreachable.
    ENETUNREACH,
    /// `ENFILE`: The system has too many open files.
    ENFILE,
    /// `ENOBUFS`: No buffer space is available.
    ENOBUFS,
    /// `ENODATA`: No data or attribute is available.
    ENODATA,
    /// `ENODEV`: The device does not exist or is unavailable.
    ENODEV,
    /// `ENOENT`: The entry does not exist.
    ENOENT,
    /// `ENOEXEC`: The executable format is not valid.
    ENOEXEC,
    /// `ENOMEM`: The system has no memory left.
    ENOMEM,
    /// `ENOSPC`: The storage has no space left.
    ENOSPC,
    /// `ENOSYS`: The operation is not implemented.
    ENOSYS,
    /// `ENOTCONN`: The socket is not connected.
    ENOTCONN,
    /// `ENOTDIR`: The entry is not a directory.
    ENOTDIR,
    /// `ENOTEMPTY`: The directory is not empty.
    ENOTEMPTY,
    /// `ENOTSOCK`: The descriptor is not a socket.
    ENOTSOCK,
    /// `ENOTSUP`: The operation is not supported.
    ENOTSUP,
    /// `ENOTTY`: The control command does not apply to this object.
    ENOTTY,
    /// `EOPNOTSUPP`: The socket does not support the operation.
    EOPNOTSUPP,
    /// `EOVERFLOW`: The value is too large for the data type.
    EOVERFLOW,
    /// `EPERM`: The operation is not permitted.
    EPERM,
    /// `EPIPE`: The pipe or connection is broken.
    EPIPE,
    /// `EPROTO`: A protocol error occurred.
    EPROTO,
    /// `EPROTONOSUPPORT`: The protocol is not supported.
    EPROTONOSUPPORT,
    /// `EROFS`: The file system is read-only.
    EROFS,
    /// `ESPIPE`: The seek is not valid.
    ESPIPE,
    /// `ESRCH`: The task does not exist.
    ESRCH,
    /// `ESTALE`: The handle is stale.
    ESTALE,
    /// `ETIMEDOUT`: The operation timed out.
    ETIMEDOUT,
    /// `EXDEV`: The operation crosses file systems.
    EXDEV,
}
