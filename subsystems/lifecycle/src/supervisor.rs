//! System shutdown pipeline over the task manager, the VFS and the power device.

use crate::{Action, Controller, Error, Stages, tasks};
use core::{future::Future, time::Duration};
use device::power::{Capabilities, GET_CAPABILITIES, POWER_OFF, RESTART, SLEEP};
use embassy_futures::select::{Either, select};
use file_system::AccessFlags;
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

/// System power device node, mounted by the platform.
pub const POWER_DEVICE_PATH: &str = "/devices/power";

/// Platform driver stop hook, run after storage was committed and unmounted.
#[allow(async_fn_in_trait)]
pub trait Drivers {
    /// Stop drivers in dependency order. Must not use unmounted storage.
    ///
    /// The supervisor drops this future after [`Supervisor::budget`] and continues with
    /// the power action.
    async fn stop(&mut self) -> Result<(), Error>;
}

/// No driver needs an explicit stop.
impl Drivers for () {
    async fn stop(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

/// Runs the pipeline for a platform: quiesce the descendants of `task`
/// (except `services`), commit storage, stop drivers, then perform the action
/// through the power device.
///
/// The power device is opened by `task` before anything is stopped, so the
/// final action does not depend on path resolution after the root filesystem
/// was unmounted, and an unsupported action fails before any work is done.
pub struct Supervisor<'a> {
    pub virtual_file_system: &'static VirtualFileSystem,
    pub time_manager: &'static time::Manager<'static>,
    /// Supervisor task; its descendants are stopped.
    pub task: TaskIdentifier,
    /// Runtime service subtrees left running (stopped by [`Drivers`]).
    pub services: &'a [TaskIdentifier],
    /// Time limit of each stage before the power action. Select a value above the longest
    /// time limit of one storage operation of the board, so that a slow device does not
    /// look like a stage that never ends. A platform whose [`Drivers`] save data selects a
    /// value above the time of that save.
    pub budget: Duration,
}

/// How long the supervisor retries opening a power device held by a request.
const OPEN_ATTEMPTS: usize = 50;
const OPEN_RETRY: Duration = Duration::from_millis(20);

impl Supervisor<'_> {
    /// Run the accepted request of `controller` once. Returns only on failure
    /// or when the final action returns.
    pub async fn run(
        &self,
        controller: &Controller,
        drivers: &mut impl Drivers,
    ) -> Result<(), Error> {
        let mut device = self.open_power_device().await;
        let capabilities = match device.as_mut() {
            Some(device) => device
                .control(GET_CAPABILITIES, &())
                .await
                .map(Capabilities)
                .unwrap_or_default(),
            None => Capabilities::NONE,
        };
        let mut stages = SystemStages {
            supervisor: self,
            device,
            capabilities,
            drivers,
        };
        // The drop closes the power device. It does not wait for a lock, which a stage
        // that did not end can still hold.
        controller.run(&mut stages, self.budget).await
    }

    async fn open_power_device(&self) -> Option<File<'static>> {
        for _ in 0..OPEN_ATTEMPTS {
            match File::open(
                self.virtual_file_system,
                self.task,
                POWER_DEVICE_PATH,
                AccessFlags::Write.into(),
            )
            .await
            {
                Ok(device) => return Some(device),
                // A concurrent privileged request briefly holds the device.
                Err(io_error::Kind::ResourceBusy) => task::Manager::sleep(OPEN_RETRY).await,
                Err(_) => return None,
            }
        }
        None
    }
}

/// Run a stage for at most `limit`. The stage is polled before the timer, so a stage that
/// can end after a long poll of another task still ends.
async fn within(
    limit: Duration,
    stage: impl Future<Output = Result<(), Error>>,
) -> Result<(), Error> {
    match select(stage, task::Manager::sleep(limit)).await {
        Either::First(result) => result,
        Either::Second(()) => Err(Error::Timeout),
    }
}

struct SystemStages<'a, 'b, D> {
    supervisor: &'a Supervisor<'b>,
    device: Option<File<'static>>,
    capabilities: Capabilities,
    drivers: &'a mut D,
}

impl<D: Drivers> Stages for SystemStages<'_, '_, D> {
    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    async fn quiesce(&mut self, budget: Duration) -> Result<(), Error> {
        let supervisor = self.supervisor;
        tasks::stop(
            supervisor.virtual_file_system.task_manager(),
            supervisor.task,
            supervisor.services,
            || supervisor.time_manager.monotonic_now(),
            budget,
        )
        .await
    }

    async fn storage(&mut self) -> Result<(), Error> {
        let supervisor = self.supervisor;
        // The only wait is for the namespace lock. After it, the commit runs in one poll, so
        // the limit cannot stop a commit in the middle.
        within(supervisor.budget, async {
            supervisor
                .virtual_file_system
                .shutdown_storage()
                .await
                .map_err(|_| Error::Storage)
        })
        .await
    }

    async fn drivers(&mut self) -> Result<(), Error> {
        within(self.supervisor.budget, self.drivers.stop()).await
    }

    async fn finalize(&mut self, action: Action, status: u8) -> Result<(), Error> {
        let device = self.device.as_mut().ok_or(Error::Unsupported)?;
        let result = match action {
            Action::PowerOff => device.control(POWER_OFF, &status).await,
            Action::Restart => device.control(RESTART, &status).await,
            Action::Sleep => device.control(SLEEP, &()).await,
        };
        result.map_err(|error| match error {
            io_error::Kind::Unsupported => Error::Unsupported,
            _ => Error::Power,
        })
    }
}
