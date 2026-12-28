use file_system::{AccessFlags, CharacterDevice, Context, ReadyEvents};
use io_error::Kind;
use portable_atomic_util::Arc;

use crate::{ItemStatic, SynchronousFile, pipe::Pipe};
use io_error::Result;

/// A readiness probe detached from the I/O context. Retaining this probe does
/// not retain the opening or postpone pipe EOF. Character devices are static, and the
/// probe gives them the shared data of the opening, which stays valid after a close.
#[derive(Clone)]
pub struct FileReadiness {
    source: Source,
    access: AccessFlags,
}

enum Source {
    Immediate,
    Pipe(Arc<Pipe>),
    Character(&'static dyn CharacterDevice, Context),
    Invalid,
}

impl Clone for Source {
    fn clone(&self) -> Self {
        match self {
            Self::Immediate => Self::Immediate,
            Self::Pipe(pipe) => Self::Pipe(pipe.clone()),
            Self::Character(device, context) => Self::Character(*device, context.share()),
            Self::Invalid => Self::Invalid,
        }
    }
}

impl FileReadiness {
    pub fn is_pipe(&self) -> bool {
        matches!(self.source, Source::Pipe(_))
    }

    /// Return the events and whether they came from a precise readiness probe.
    pub fn events(&self, mut interests: ReadyEvents) -> Result<(ReadyEvents, bool)> {
        interests.set(
            ReadyEvents::READ,
            interests.contains(ReadyEvents::READ) && self.access.contains(AccessFlags::Read),
        );
        interests.set(
            ReadyEvents::WRITE,
            interests.contains(ReadyEvents::WRITE) && self.access.contains(AccessFlags::Write),
        );
        match &self.source {
            Source::Immediate => Ok((interests, true)),
            Source::Pipe(pipe) => Ok((pipe.readiness(self.access, interests), true)),
            Source::Character(device, context) => {
                Ok(match device.readiness(context, interests)? {
                    Some(events) => (events, true),
                    None => (interests, false),
                })
            }
            Source::Invalid => Err(Kind::BadDescriptor),
        }
    }
}

impl SynchronousFile<'_> {
    pub fn readiness(&self) -> FileReadiness {
        let source = match &self.item {
            ItemStatic::File(_) | ItemStatic::BlockDevice(_) => Source::Immediate,
            ItemStatic::Pipe(pipe) => Source::Pipe(pipe.clone()),
            ItemStatic::CharacterDevice(device) => Source::Character(*device, self.context.share()),
            _ => Source::Invalid,
        };
        FileReadiness {
            source,
            access: self.flags.get_access(),
        }
    }

    pub fn pipe_bytes_available(&self) -> Result<usize> {
        match &self.item {
            ItemStatic::Pipe(pipe) => Ok(pipe.bytes_available()),
            _ => Err(Kind::Unsupported),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_of_a_probe_answers_as_its_original() {
        let read = ReadyEvents::READ;
        for (source, expected) in [
            (Source::Immediate, Ok((read, true))),
            (Source::Invalid, Err(Kind::BadDescriptor)),
        ] {
            let probe = FileReadiness {
                source,
                access: AccessFlags::Read,
            };
            assert_eq!(probe.events(read), expected);
            assert_eq!(probe.clone().events(read), expected);
        }
    }
}
