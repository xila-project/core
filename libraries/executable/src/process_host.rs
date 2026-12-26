use abi_application::{ProcessHost, SpawnFuture, SpawnRequest, Status};
use alloc::boxed::Box;

use virtual_file_system::VirtualFileSystem;

use crate::{
    Error, ExecutableContext, ExecutableSource, Launch, NetworkRights, Standard, execute_inner,
};

/// The status a failed spawn reports to the native caller.
fn status(error: Error) -> Status {
    match error {
        Error::FileSystem(kind) => kind.into(),
        Error::Task(error) => io_error::Kind::from(error).into(),
        Error::PermissionDenied => Status::PermissionDenied,
        // The file is not an image this firmware can run.
        Error::FailedToGetMainFunction => Status::ExecFormat,
        Error::InvalidStackSize => Status::InvalidState,
        #[cfg(feature = "native-executables")]
        Error::NativeFileTooLarge => Status::OutOfMemory,
        #[cfg(feature = "native-executables")]
        Error::Native(
            native_loader::Error::AllocationFailed
            | native_loader::Error::ImageTooLarge
            | native_loader::Error::StackTooLarge { .. },
        ) => Status::OutOfMemory,
        #[cfg(feature = "native-executables")]
        Error::Native(native_loader::Error::FinalizationFailed) => Status::InputOutput,
        #[cfg(feature = "native-executables")]
        Error::Native(_) => Status::ExecFormat,
        #[cfg(feature = "native-stored-executables")]
        Error::StoredProgram(_) => Status::ExecFormat,
    }
}

/// A native process spawns children through the executable context it was launched
/// from: the same permission checks, formats and task tree as any other launch.
impl ProcessHost for ExecutableContext {
    fn task_manager(&self) -> &'static task::Manager {
        self.task_manager
    }

    fn virtual_file_system(&self) -> &'static VirtualFileSystem {
        self.virtual_file_system
    }

    #[cfg(feature = "graphics")]
    fn graphics_manager(&self) -> Option<&'static graphics::Manager> {
        self.graphics_manager
    }

    #[cfg(feature = "network")]
    fn network_manager(&self) -> Option<&'static network::Manager> {
        self.network_manager
    }

    fn spawn(&'static self, request: SpawnRequest) -> SpawnFuture {
        Box::pin(async move {
            let SpawnRequest {
                name,
                executable,
                statistics,
                arguments,
                environment,
                standard_input,
                standard_output,
                standard_error,
                home,
                network,
                ..
            } = request;
            let standard = Standard::new(self, standard_input, standard_output, standard_error);
            #[cfg(not(feature = "native-executables"))]
            let _ = home;
            let launch = Launch {
                environment,
                home: None,
                #[cfg(feature = "native-executables")]
                pinned_home: home,
                identity: None,
                #[cfg(feature = "terminal_interrupt")]
                follow_interrupts: false,
                // Checked against the parent's rights by `xila_process_spawn`.
                network: u8::try_from(network)
                    .ok()
                    .and_then(NetworkRights::from_bits)
                    .ok_or(Status::InvalidArgument)?,
            };
            // The child's coroutine must stay on the spawner's executor.
            execute_inner(
                self,
                ExecutableSource::Opened {
                    name: &name,
                    file: executable,
                    statistics,
                },
                arguments,
                standard,
                None,
                launch,
            )
            .await
            .map_err(status)
        })
    }
}

#[cfg(all(test, feature = "native-executables"))]
mod tests {
    use super::*;

    #[test]
    fn a_stack_above_the_maximum_is_not_a_damaged_file() {
        let error = native_loader::Error::StackTooLarge {
            declared: 12288,
            maximum: 8192,
        };
        assert_eq!(status(Error::Native(error)), Status::OutOfMemory);
        let error = native_loader::Error::InvalidAbiNote;
        assert_eq!(status(Error::Native(error)), Status::ExecFormat);
    }
}
