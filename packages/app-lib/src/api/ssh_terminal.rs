use crate::ErrorKind;
use crate::api::ssh_capabilities::{reprobe_on_denial, require_terminal};
use crate::api::ssh_files::with_client;
use crate::ssh::manager::{Retry, SshSessions};
use crate::ssh::shell::quote;
use crate::ssh::terminal::{TerminalEvent, TerminalSession, TerminalSink};
use crate::state::State;
use base64::Engine;
use serde::Serialize;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SshTerminalEvent {
    /// Raw bytes from the terminal, base64 encoded.
    Output {
        data: String,
    },
    Closed,
}

pub type TerminalListener = Arc<dyn Fn(SshTerminalEvent) -> bool + Send + Sync>;

fn sink_for(listener: TerminalListener) -> TerminalSink {
    Arc::new(move |event| match event {
        TerminalEvent::Output(bytes) => listener(SshTerminalEvent::Output {
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
        }),
        TerminalEvent::Closed => listener(SshTerminalEvent::Closed),
    })
}

fn live_session(id: &str) -> crate::Result<Arc<TerminalSession>> {
    SshSessions::global()
        .terminal(id)
        .ok_or_else(|| ErrorKind::SshTerminalClosed.into())
}

/// Shows the terminal of a server to `listener`. A session that is already
/// open is taken over, with the end of what it printed; otherwise a new shell
/// opens in the server's folder. Needs a server that opens a terminal.
#[tracing::instrument(skip(listener, before_prompt))]
pub async fn open(
    id: &str,
    cols: u32,
    rows: u32,
    before_prompt: Option<String>,
    listener: TerminalListener,
) -> crate::Result<()> {
    let state = State::get().await?;
    require_terminal(&state, id).await?;
    let sink = sink_for(listener);

    let before_prompt = before_prompt.unwrap_or_default();
    if let Some(session) = SshSessions::global().terminal(id) {
        session.attach(sink, before_prompt.as_bytes());
        return session.resize(cols, rows);
    }
    let opened = with_client(id, Retry::Never, |client| async move {
        let channel = client.open_terminal(cols, rows).await?;
        Ok((channel, client.root().to_owned()))
    })
    .await;
    let (channel, root) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            reprobe_on_denial(id, &error).await;
            return Err(error);
        }
    };
    let session = TerminalSession::start(channel);
    session.attach(sink, before_prompt.as_bytes());
    session.write(format!("cd {} && clear\n", quote(&root)).as_bytes())?;
    SshSessions::global().set_terminal(id, session);
    Ok(())
}

#[tracing::instrument(skip(data))]
pub fn write(id: &str, data: &str) -> crate::Result<()> {
    live_session(id)?.write(data.as_bytes())
}

#[tracing::instrument]
pub fn resize(id: &str, cols: u32, rows: u32) -> crate::Result<()> {
    live_session(id)?.resize(cols, rows)
}

/// Stops sending output to the view. The session keeps running.
#[tracing::instrument]
pub fn detach(id: &str) {
    if let Some(session) = SshSessions::global().terminal(id) {
        session.detach();
    }
}

#[tracing::instrument]
pub fn close(id: &str) {
    SshSessions::global().close_terminal(id);
}
