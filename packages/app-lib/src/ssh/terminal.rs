use crate::ErrorKind;
use parking_lot::Mutex;
use russh::{ChannelMsg, client};
use std::sync::Arc;
use tokio::sync::mpsc;

pub const SCROLLBACK_BYTES: usize = 512 * 1024;
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
const MAX_DIMENSION: u32 = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    Output(Vec<u8>),
    Closed,
}

/// Receives what the terminal prints. Returning `false` detaches it.
pub type TerminalSink = Arc<dyn Fn(TerminalEvent) -> bool + Send + Sync>;

enum Command {
    Input(Vec<u8>),
    Resize(u32, u32),
    Close,
}

#[derive(Default)]
struct Shared {
    scrollback: Vec<u8>,
    sink: Option<TerminalSink>,
    closed: bool,
}

impl Shared {
    fn push(&mut self, data: &[u8]) {
        self.scrollback.extend_from_slice(data);
        if self.scrollback.len() > SCROLLBACK_BYTES {
            let excess = self.scrollback.len() - SCROLLBACK_BYTES;
            self.scrollback.drain(..excess);
        }
        if let Some(sink) = &self.sink
            && !sink(TerminalEvent::Output(data.to_vec()))
        {
            self.sink = None;
        }
    }

    fn close(&mut self) {
        self.closed = true;
        if let Some(sink) = self.sink.take() {
            sink(TerminalEvent::Closed);
        }
    }
}

/// An interactive shell on its own channel of the SSH connection. It keeps
/// running without a listener, and keeps the end of its output, so that a
/// view that comes back sees where the session was.
pub struct TerminalSession {
    commands: mpsc::UnboundedSender<Command>,
    shared: Arc<Mutex<Shared>>,
}

fn clamp(size: u32) -> u32 {
    size.clamp(1, MAX_DIMENSION)
}

impl TerminalSession {
    pub fn start(channel: russh::Channel<client::Msg>) -> Arc<Self> {
        let (commands, receiver) = mpsc::unbounded_channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        tokio::spawn(run(channel, receiver, shared.clone()));
        Arc::new(Self { commands, shared })
    }

    pub fn is_closed(&self) -> bool {
        self.shared.lock().closed || self.commands.is_closed()
    }

    /// Shows the kept output to `sink`, with `before_prompt` put in front of
    /// its last line (the prompt of an idle shell), then keeps sending it what
    /// comes. `before_prompt` is only shown, never kept.
    pub fn attach(&self, sink: TerminalSink, before_prompt: &[u8]) {
        let mut shared = self.shared.lock();
        let replay =
            with_text_before_last_line(&shared.scrollback, before_prompt);
        if !replay.is_empty() && !sink(TerminalEvent::Output(replay)) {
            return;
        }
        if shared.closed {
            sink(TerminalEvent::Closed);
            return;
        }
        shared.sink = Some(sink);
    }

    pub fn detach(&self) {
        self.shared.lock().sink = None;
    }

    pub fn write(&self, data: &[u8]) -> crate::Result<()> {
        if data.len() > MAX_INPUT_BYTES {
            return Err(crate::ssh::validation::invalid(
                "terminal input",
                "is too long",
            ));
        }
        self.commands
            .send(Command::Input(data.to_vec()))
            .map_err(|_| ErrorKind::SshTerminalClosed.into())
    }

    pub fn resize(&self, cols: u32, rows: u32) -> crate::Result<()> {
        self.commands
            .send(Command::Resize(clamp(cols), clamp(rows)))
            .map_err(|_| ErrorKind::SshTerminalClosed.into())
    }

    pub fn close(&self) {
        let _ = self.commands.send(Command::Close);
    }
}

pub fn with_text_before_last_line(output: &[u8], text: &[u8]) -> Vec<u8> {
    let start = output
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |newline| newline + 1);
    let mut shown = Vec::with_capacity(output.len() + text.len());
    shown.extend_from_slice(&output[..start]);
    shown.extend_from_slice(text);
    shown.extend_from_slice(&output[start..]);
    shown
}

async fn run(
    mut channel: russh::Channel<client::Msg>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    shared: Arc<Mutex<Shared>>,
) {
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                Some(Command::Input(bytes)) => {
                    if channel.data_bytes(bytes).await.is_err() {
                        break;
                    }
                }
                Some(Command::Resize(cols, rows)) => {
                    if channel.window_change(cols, rows, 0, 0).await.is_err() {
                        break;
                    }
                }
                Some(Command::Close) | None => {
                    let _ = channel.close().await;
                    break;
                }
            },
            message = channel.wait() => match message {
                Some(
                    ChannelMsg::Data { data }
                    | ChannelMsg::ExtendedData { data, .. },
                ) => {
                    shared.lock().push(&data);
                }
                Some(ChannelMsg::Eof | ChannelMsg::Close) | None => break,
                Some(_) => {}
            },
        }
    }
    shared.lock().close();
    commands.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scrollback_keeps_only_the_end() {
        let mut shared = Shared::default();
        shared.push(&vec![b'a'; SCROLLBACK_BYTES]);
        shared.push(b"tail");
        assert_eq!(shared.scrollback.len(), SCROLLBACK_BYTES);
        assert!(shared.scrollback.ends_with(b"tail"));
    }

    #[test]
    fn a_sink_that_declines_is_dropped() {
        let mut shared = Shared {
            sink: Some(Arc::new(|_| false)),
            ..Shared::default()
        };
        shared.push(b"x");
        assert!(shared.sink.is_none());
    }

    #[test]
    fn sizes_stay_in_a_sane_range() {
        assert_eq!(clamp(0), 1);
        assert_eq!(clamp(80), 80);
        assert_eq!(clamp(1_000_000), MAX_DIMENSION);
    }
}
