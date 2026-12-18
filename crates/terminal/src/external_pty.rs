//! Terminals whose PTY belongs to another process, such as an SSH server.

use std::{process::ExitStatus, sync::Arc, time::Instant};

use futures::{
    FutureExt as _, StreamExt as _,
    channel::{
        mpsc::{UnboundedReceiver, UnboundedSender},
        oneshot,
    },
};
use gpui::{BackgroundExecutor, Task};

use crate::{
    PtyEvent, TerminalBackendEvent, TerminalBounds,
    alacritty::{AlacrittyTermLock, OutputParser},
};

/// A PTY that another process owns, such as the one that an SSH server allocates for a
/// command, which the terminal reads and writes through channels.
pub struct ExternalPty {
    /// What the program writes to the PTY. The channel closes when the PTY closes.
    pub output: UnboundedReceiver<Vec<u8>>,
    /// Receives the input of the terminal. The terminal closes it to close the PTY.
    pub input: UnboundedSender<Vec<u8>>,
    /// Receives the number of columns and rows of the terminal when they change.
    pub resize: UnboundedSender<(u16, u16)>,
    /// The exit code of the program, if it is known, once the PTY closes.
    pub exit_code: oneshot::Receiver<i32>,
}

/// The channels of an [`ExternalPty`] that a terminal uses, and the task that parses its output.
pub(crate) struct ExternalPtySender {
    input: UnboundedSender<Vec<u8>>,
    resize: UnboundedSender<(u16, u16)>,
    _output: Task<()>,
}

impl ExternalPtySender {
    /// Parses the output of `pty` into `term` and reports it with `events_tx`, like the event
    /// loop of a local PTY.
    pub(crate) fn new(
        pty: ExternalPty,
        term: Arc<AlacrittyTermLock>,
        events_tx: UnboundedSender<PtyEvent>,
        executor: &BackgroundExecutor,
    ) -> Self {
        let ExternalPty {
            mut output,
            input,
            resize,
            exit_code,
        } = pty;
        let timers = executor.clone();
        let output = executor.spawn(async move {
            let mut parser = OutputParser::new();
            loop {
                let sync_deadline = parser.sync_deadline();
                let sync_timeout = async {
                    match sync_deadline {
                        Some(deadline) => {
                            timers
                                .timer(deadline.saturating_duration_since(Instant::now()))
                                .await;
                        }
                        None => futures::future::pending::<()>().await,
                    }
                };
                futures::select_biased! {
                    bytes = output.next() => match bytes {
                        Some(bytes) => parser.advance(&mut term.lock(), &bytes),
                        None => break,
                    },
                    // A synchronized update ends when the program sends nothing more before
                    // its timeout.
                    () = sync_timeout.fuse() => parser.stop_sync(&mut term.lock()),
                }
                events_tx
                    .unbounded_send(PtyEvent::Event(TerminalBackendEvent::Wakeup, 0))
                    .ok();
            }
            if let Ok(exit_code) = exit_code.await {
                events_tx
                    .unbounded_send(PtyEvent::Event(
                        TerminalBackendEvent::ChildExit(exit_status(exit_code)),
                        0,
                    ))
                    .ok();
            }
            events_tx
                .unbounded_send(PtyEvent::Event(TerminalBackendEvent::Exit, 0))
                .ok();
        });
        Self {
            input,
            resize,
            _output: output,
        }
    }

    pub(crate) fn notify(&self, input: Vec<u8>) {
        self.input.unbounded_send(input).ok();
    }

    pub(crate) fn resize(&self, bounds: TerminalBounds) {
        let columns = u16::try_from(bounds.num_columns()).unwrap_or(u16::MAX);
        let rows = u16::try_from(bounds.num_lines()).unwrap_or(u16::MAX);
        self.resize.unbounded_send((columns, rows)).ok();
    }

    pub(crate) fn shutdown(&self) {
        self.input.close_channel();
        self.resize.close_channel();
    }
}

#[cfg(unix)]
fn exit_status(exit_code: i32) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt as _;
    ExitStatus::from_raw(exit_code << 8)
}

#[cfg(windows)]
fn exit_status(exit_code: i32) -> ExitStatus {
    use std::os::windows::process::ExitStatusExt as _;
    ExitStatus::from_raw(exit_code as u32)
}
