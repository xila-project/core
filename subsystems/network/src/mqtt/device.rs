//! The MQTT client character device.

use alloc::vec::Vec;
use core::sync::atomic::Ordering;
use core::task::{Context as TaskContext, Poll};

use device::mqtt::{MAXIMUM_QUALITY, PROTOCOL_3_1_1};
use file_system::{
    BaseOperations, CharacterDevice, Context, MountOperations, ReadyEvents, Size,
    readiness::notify_readiness,
};
use io_error::{Kind, Result};
use portable_atomic_util::Arc;
use zeroize::Zeroizing;

use super::{
    Configuration,
    frame::{Command, Connect},
    session::{self, Event, Phase, Shared, Tls},
};
use crate::Manager;

/// The most that an MQTT packet adds to the frame that carries its fields: the fixed header,
/// the packet identifier and the property length. A frame must fit the transmit buffer with it.
/// A command that waits for an acknowledgement has less room: see [`Connect::reserved_size`].
const PACKET_OVERHEAD: usize = 8;

/// What `write` does with a command.
enum Action {
    Start,
    Queue,
}

/// A character device. Each opening is one MQTT session. See the [module documentation](super).
pub struct MqttClientDevice {
    manager: &'static Manager,
    task_manager: &'static task::Manager,
    configuration: Configuration,
    tls: Tls,
}

impl MqttClientDevice {
    pub const fn new(
        manager: &'static Manager,
        task_manager: &'static task::Manager,
        configuration: Configuration,
    ) -> Self {
        Self {
            manager,
            task_manager,
            configuration,
            #[cfg(feature = "transport_layer_security")]
            tls: None,
            #[cfg(not(feature = "transport_layer_security"))]
            tls: (),
        }
    }

    /// Let applications connect with TLS. Without the service, a `CONNECT` command that asks
    /// for TLS fails.
    #[cfg(feature = "transport_layer_security")]
    pub const fn with_tls(mut self, service: &'static crate::tls::Service) -> Self {
        self.tls = Some(service);
        self
    }

    fn shared(context: &Context) -> Result<&Shared> {
        context
            .get_shared_data_of_type::<Shared>()
            .ok_or(Kind::InvalidState)
    }

    /// Return the state for the task of the opening.
    fn owned(context: &Context) -> Result<Arc<Shared>> {
        context
            .share()
            .take_shared_data_of_type()
            .ok_or(Kind::InvalidState)
    }

    /// Spawn the worker. The caller has set the phase to `Running`.
    fn start(&self, worker: Arc<Shared>, connect_frame: &[u8]) -> Result<()> {
        let mut owned = Zeroizing::new(Vec::new());
        owned
            .try_reserve_exact(connect_frame.len())
            .map_err(|_| Kind::OutOfMemory)?;
        owned.extend_from_slice(connect_frame);
        let (manager, tls, configuration) = (self.manager, self.tls, self.configuration);
        let spawned = self.task_manager.spawn_send(
            task::Manager::ROOT_TASK_IDENTIFIER,
            "MQTT session",
            None,
            move |_| async move {
                session::run(manager, tls, &worker, configuration, owned).await;
            },
        );
        if spawned.is_err() {
            return Err(Kind::ResourceBusy);
        }
        Ok(())
    }
}

impl BaseOperations for MqttClientDevice {
    fn open(&self, context: &mut Context) -> Result<()> {
        *context = Context::new_shared(Shared::new());
        Ok(())
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        if let Some(shared) = context.take_shared_data_of_type::<Shared>()
            && shared.openings.fetch_sub(1, Ordering::AcqRel) == 1
        {
            shared.close();
        }
        Ok(())
    }

    fn read(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> Poll<Result<usize>> {
        let shared = Self::shared(context)?;
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        loop {
            let copied = shared.with_state(|state| {
                let (event, cursor) = state.partial.as_mut()?;
                let bytes = event.bytes();
                let length = buffer.len().min(bytes.len() - *cursor);
                buffer[..length].copy_from_slice(&bytes[*cursor..*cursor + length]);
                *cursor += length;
                if *cursor == bytes.len() {
                    state.partial = None;
                }
                Some(length)
            });
            if let Some(length) = copied {
                return Poll::Ready(Ok(length));
            }
            match shared.events.poll_receive(cx) {
                Poll::Ready(event) => shared.with_state(|state| {
                    if event.is_empty() {
                        // The end marker of the worker. The last event follows.
                        state.end_of_stream = true;
                        state.partial = state
                            .disconnected
                            .take()
                            .map(|last| (Event::Disconnected(last), 0));
                    } else {
                        state.partial = Some((Event::Frame(event), 0));
                    }
                }),
                Poll::Pending => {
                    let (phase, end_of_stream) =
                        shared.with_state(|state| (state.phase, state.end_of_stream));
                    return match phase {
                        Phase::Idle => Poll::Ready(Err(Kind::NotConnected)),
                        _ if end_of_stream => Poll::Ready(Ok(0)),
                        _ => Poll::Pending,
                    };
                }
            }
        }
    }

    fn write(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &[u8],
        _: Size,
    ) -> Poll<Result<usize>> {
        let shared = Self::shared(context)?;
        let transmit_buffer_size = usize::from(self.configuration.transmit_buffer_size);
        if buffer.len() + PACKET_OVERHEAD > transmit_buffer_size {
            return Poll::Ready(Err(Kind::MessageTooLarge));
        }
        let command = Command::parse(buffer)?;
        let is_connect = matches!(command, Command::Connect(_));
        let room = match &command {
            // The room is not larger than the buffer, so it fits 16 bits.
            Command::Connect(connect) => {
                transmit_buffer_size.saturating_sub(connect.reserved_size()) as u16
            }
            _ => 0,
        };
        let is_acknowledged = command.is_acknowledged();
        let can_resume = matches!(
            command,
            Command::Connect(Connect {
                version: PROTOCOL_3_1_1,
                clean_session: false,
                ..
            })
        );
        let is_quality_2 = matches!(
            command,
            Command::Publish {
                quality: MAXIMUM_QUALITY,
                ..
            }
        );
        // One critical section checks the phase and changes it: two writes of `CONNECT` cannot
        // start two workers.
        let action = shared.with_state(|state| match (state.phase, is_connect) {
            (Phase::Idle, true) => {
                state.phase = Phase::Running;
                state.can_resume = can_resume;
                state.room = room;
                Ok(Action::Start)
            }
            (Phase::Idle, false) => Err(Kind::NotConnected),
            (Phase::Running | Phase::Finished, true) => Err(Kind::InvalidState),
            (Phase::Finished, false) => Err(Kind::BrokenPipe),
            (Phase::Running, false) if is_quality_2 && state.can_resume => Err(Kind::Unsupported),
            (Phase::Running, false)
                if is_acknowledged && buffer.len() > usize::from(state.room) =>
            {
                Err(Kind::MessageTooLarge)
            }
            (Phase::Running, false) => Ok(Action::Queue),
        });
        match action? {
            Action::Start => {
                if let Err(error) =
                    Self::owned(context).and_then(|worker| self.start(worker, buffer))
                {
                    shared.with_state(|state| state.phase = Phase::Idle);
                    notify_readiness();
                    return Poll::Ready(Err(error));
                }
                Poll::Ready(Ok(buffer.len()))
            }
            Action::Queue => {
                if shared.commands.poll_ready_to_send(cx).is_pending() {
                    return Poll::Pending;
                }
                let mut owned = Vec::new();
                owned
                    .try_reserve_exact(buffer.len())
                    .map_err(|_| Kind::OutOfMemory)?;
                owned.extend_from_slice(buffer);
                if shared.commands.try_send(owned).is_err() {
                    // Another writer took the room: try again.
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
                Poll::Ready(Ok(buffer.len()))
            }
        }
    }

    fn clone_context(&self, context: &Context) -> Result<Context> {
        let shared = Self::shared(context)?;
        shared.openings.fetch_add(1, Ordering::AcqRel);
        Ok(context.share())
    }
}

impl MountOperations for MqttClientDevice {}
impl CharacterDevice for MqttClientDevice {
    fn readiness(&self, context: &Context, interests: ReadyEvents) -> Result<Option<ReadyEvents>> {
        let shared = Self::shared(context)?;
        let (phase, partial) = shared.with_state(|state| (state.phase, state.partial.is_some()));
        // Without a session, an operation returns at once.
        let running = phase == Phase::Running;
        let mut events = ReadyEvents::empty();
        events.set(
            ReadyEvents::READ,
            !running || partial || !shared.events.is_empty(),
        );
        events.set(ReadyEvents::WRITE, !running || !shared.commands.is_full());
        events &= interests;
        events.set(ReadyEvents::HANGUP, phase == Phase::Finished);
        Ok(Some(events))
    }
}
