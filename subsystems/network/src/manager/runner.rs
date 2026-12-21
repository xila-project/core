use crate::manager::stack::Stack;
use core::time::Duration;
use embassy_futures::select::select;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use portable_atomic_util::Arc;
use smoltcp::phy::Device;

/// A signal used to wake the runner when an interface or socket changes.
pub(crate) type WakeSignal = Arc<Signal<CriticalSectionRawMutex, ()>>;

pub(crate) struct StackRunner<T> {
    stack: Stack,
    device: T,
    wake_signal: WakeSignal,
}

const MAX_POLL_INTERVAL: Duration = Duration::from_millis(20);

impl<T> StackRunner<T>
where
    T: Device,
{
    pub(crate) fn new(stack: Stack, device: T, wake_signal: WakeSignal) -> Self {
        Self {
            stack,
            device,
            wake_signal,
        }
    }

    pub(crate) async fn run(&mut self) -> ! {
        loop {
            let (next_poll_in, changed) = self
                .stack
                .with_mutable_no_wake(|stack_inner| {
                    if stack_inner.get_state() {
                        let (delay, changed) = stack_inner.poll(&mut self.device);
                        (
                            Some(delay.unwrap_or(MAX_POLL_INTERVAL).min(MAX_POLL_INTERVAL)),
                            changed,
                        )
                    } else {
                        // Packet processing is suspended. Only the retirement
                        // limit of dropped sockets needs a timer.
                        (stack_inner.reap_retired_sockets(), false)
                    }
                })
                .await;
            if changed {
                file_system::readiness::notify_readiness();
            }

            // The signal retains notifications sent before the wait starts.
            match next_poll_in {
                Some(delay) if delay.is_zero() => embassy_futures::yield_now().await,
                Some(delay) => {
                    select(self.wake_signal.wait(), task::sleep(delay)).await;
                }
                None => self.wake_signal.wait().await,
            }
        }
    }
}

#[cfg(test)]
mod tests;
