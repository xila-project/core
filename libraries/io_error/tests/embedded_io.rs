use embedded_io::{Error as _, ErrorKind};
use io_error::Kind;

#[test]
fn a_kind_keeps_its_meaning_through_embedded_io() {
    for (kind, expected) in [
        (Kind::NotFound, ErrorKind::NotFound),
        (Kind::PermissionDenied, ErrorKind::PermissionDenied),
        (Kind::AlreadyExists, ErrorKind::AlreadyExists),
        (Kind::OutOfMemory, ErrorKind::OutOfMemory),
        (Kind::Unsupported, ErrorKind::Unsupported),
        // Generic I/O must never ask a caller to retry with `Interrupted`.
        (Kind::InputOutput, ErrorKind::Other),
        // Storage exhaustion is not memory exhaustion.
        (Kind::NoSpace, ErrorKind::Other),
    ] {
        assert_eq!(kind.kind(), expected, "{kind:?}");
    }
}
