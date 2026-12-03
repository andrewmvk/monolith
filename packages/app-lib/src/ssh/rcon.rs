//! A minimal client for the Minecraft remote console (RCON) protocol.
//!
//! Packets are little-endian: a length, a request id, a type, a NUL
//! terminated payload and one more NUL. The stream is generic so that it can
//! run over an SSH tunnel as well as over a plain TCP connection.
//!
//! The Minecraft server reads one packet per `read` call and closes the
//! connection when what it read is not exactly one packet. So a packet is
//! always sent alone, as one write, and the next one only after the answer to
//! the last has been read.
use crate::ErrorKind;
use crate::ssh::connection::TunnelError;
use crate::ssh::sftp::SftpClient;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

#[cfg(test)]
const TYPE_RESPONSE: i32 = 0;
const TYPE_COMMAND: i32 = 2;
const TYPE_LOGIN: i32 = 3;

const AUTH_FAILED_ID: i32 = -1;
const LOGIN_ID: i32 = 1;
const PACKET_OVERHEAD: usize = 10;
const MAX_PACKET_LEN: usize = 64 * 1024;
/// The server splits a longer response into packets of this many payload
/// bytes; a shorter packet ends the response.
const FRAGMENT_LEN: usize = 4096;
/// The largest payload the Minecraft server accepts from a client.
pub const MAX_COMMAND_BYTES: usize = 1446;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(5);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait for more fragments after a full fragment, which a
/// response of exactly that size is not followed by.
const FRAGMENT_IDLE: Duration = Duration::from_millis(750);

pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

pub type BoxedStream = Box<dyn AsyncStream>;

/// Opens the byte stream to the RCON port `port` through an SSH tunnel to
/// `target`, an address as seen from the SSH host. RCON is not encrypted, so
/// a host that refuses port forwarding is an error: the password is never
/// sent over the network in the clear.
pub async fn open_stream(
    client: &SftpClient,
    target: &str,
    port: u16,
) -> crate::Result<BoxedStream> {
    match client.open_tunnel(target, port).await {
        Ok(stream) => Ok(Box::new(stream)),
        Err(TunnelError::Disconnected) => {
            Err(ErrorKind::SshDisconnected.into())
        }
        Err(TunnelError::TargetUnreachable) => {
            Err(ErrorKind::SshRconUnreachable(format!(
                "nothing is listening on RCON port {port}; is the server running?"
            ))
            .into())
        }
        Err(TunnelError::Refused) => Err(ErrorKind::SshRconTunnelRefused.into()),
    }
}

#[derive(Debug)]
pub enum RconError {
    AuthFailed,
    /// The connection ended or broke after the command was written, so the
    /// command may or may not have run.
    Closed,
    /// The connection was already closed when the command was written, so
    /// the command never reached the server.
    NotSent,
    TimedOut,
    CommandTooLong,
    Protocol(String),
}

impl RconError {
    fn from_io(error: std::io::Error) -> Self {
        use std::io::ErrorKind::{
            BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof,
        };
        match error.kind() {
            UnexpectedEof | ConnectionReset | ConnectionAborted
            | BrokenPipe => Self::Closed,
            _ => Self::Protocol(error.to_string()),
        }
    }
}

struct Packet {
    id: i32,
    kind: i32,
    payload: Vec<u8>,
}

pub struct RconClient<S> {
    stream: S,
    next_id: i32,
    /// Bytes read from the stream that do not yet form a whole packet, so a
    /// read that is cancelled loses nothing.
    buffer: Vec<u8>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> RconClient<S> {
    /// Authenticates on `stream`. A rejected password is
    /// [`RconError::AuthFailed`].
    pub async fn login(stream: S, password: &str) -> Result<Self, RconError> {
        let mut client = Self {
            stream,
            next_id: LOGIN_ID + 1,
            buffer: Vec::new(),
        };
        timeout(LOGIN_TIMEOUT, client.authenticate(password))
            .await
            .map_err(|_| RconError::TimedOut)??;
        Ok(client)
    }

    async fn authenticate(&mut self, password: &str) -> Result<(), RconError> {
        self.write_packet(LOGIN_ID, TYPE_LOGIN, password.as_bytes())
            .await?;
        loop {
            let packet = self.read_packet().await?;
            if packet.kind != TYPE_COMMAND {
                continue;
            }
            return if packet.id == AUTH_FAILED_ID {
                Err(RconError::AuthFailed)
            } else {
                Ok(())
            };
        }
    }

    /// Runs `command` and returns its output.
    ///
    /// Only the command is sent. The server splits long output into packets
    /// of [`FRAGMENT_LEN`] bytes, and the first shorter one ends it.
    pub async fn command(
        &mut self,
        command: &str,
    ) -> Result<String, RconError> {
        if command.len() > MAX_COMMAND_BYTES {
            return Err(RconError::CommandTooLong);
        }
        let command_id = self.take_id();
        self.write_packet(command_id, TYPE_COMMAND, command.as_bytes())
            .await
            .map_err(|error| match error {
                RconError::Closed => RconError::NotSent,
                other => other,
            })?;

        let output =
            timeout(RESPONSE_TIMEOUT, self.collect_response(command_id))
                .await
                .map_err(|_| RconError::TimedOut)??;
        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    async fn collect_response(
        &mut self,
        command_id: i32,
    ) -> Result<Vec<u8>, RconError> {
        let mut output = Vec::new();
        let mut received = false;
        loop {
            let packet = if received && self.buffer.is_empty() {
                match timeout(FRAGMENT_IDLE, self.read_packet()).await {
                    Ok(packet) => packet?,
                    Err(_) if self.buffer.is_empty() => return Ok(output),
                    Err(_) => self.read_packet().await?,
                }
            } else {
                self.read_packet().await?
            };
            if packet.id == AUTH_FAILED_ID {
                return Err(RconError::AuthFailed);
            }
            if packet.id != command_id {
                continue;
            }
            received = true;
            let last = packet.payload.len() < FRAGMENT_LEN;
            output.extend_from_slice(&packet.payload);
            if last {
                return Ok(output);
            }
        }
    }

    fn take_id(&mut self) -> i32 {
        let id = self.next_id;
        self.next_id = if id >= i32::MAX - 1 {
            LOGIN_ID + 1
        } else {
            id + 1
        };
        id
    }

    async fn write_packet(
        &mut self,
        id: i32,
        kind: i32,
        payload: &[u8],
    ) -> Result<(), RconError> {
        let length = (PACKET_OVERHEAD + payload.len()) as i32;
        let mut buffer = Vec::with_capacity(4 + length as usize);
        buffer.extend_from_slice(&length.to_le_bytes());
        buffer.extend_from_slice(&id.to_le_bytes());
        buffer.extend_from_slice(&kind.to_le_bytes());
        buffer.extend_from_slice(payload);
        buffer.extend_from_slice(&[0, 0]);
        self.stream
            .write_all(&buffer)
            .await
            .map_err(RconError::from_io)?;
        self.stream.flush().await.map_err(RconError::from_io)
    }

    /// Reads the next packet. Cancelling this keeps the bytes read so far.
    async fn read_packet(&mut self) -> Result<Packet, RconError> {
        loop {
            if let Some(packet) = self.take_packet()? {
                return Ok(packet);
            }
            let read = self
                .stream
                .read_buf(&mut self.buffer)
                .await
                .map_err(RconError::from_io)?;
            if read == 0 {
                return Err(RconError::Closed);
            }
        }
    }

    fn take_packet(&mut self) -> Result<Option<Packet>, RconError> {
        let Some(header) = self.buffer.first_chunk::<4>() else {
            return Ok(None);
        };
        let length = i32::from_le_bytes(*header);
        let length = usize::try_from(length)
            .ok()
            .filter(|length| {
                (PACKET_OVERHEAD..=MAX_PACKET_LEN).contains(length)
            })
            .ok_or_else(|| {
                RconError::Protocol(format!("invalid packet length {length}"))
            })?;
        if self.buffer.len() < 4 + length {
            return Ok(None);
        }
        let body: Vec<u8> = self.buffer.drain(..4 + length).skip(4).collect();
        Ok(Some(Packet {
            id: i32::from_le_bytes(body[0..4].try_into().expect("4 bytes")),
            kind: i32::from_le_bytes(body[4..8].try_into().expect("4 bytes")),
            payload: body[8..length - 2].to_vec(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::tests::{
        Behavior, connected_client, error_kind, start_server,
    };
    use tokio::io::{DuplexStream, duplex};
    use tokio::net::TcpListener;

    const PASSWORD: &str = "hunter2";

    async fn read_request<S: AsyncRead + Unpin>(
        stream: &mut S,
    ) -> Option<Packet> {
        let mut header = [0_u8; 4];
        stream.read_exact(&mut header).await.ok()?;
        let length = i32::from_le_bytes(header) as usize;
        let mut body = vec![0_u8; length];
        stream.read_exact(&mut body).await.ok()?;
        Some(Packet {
            id: i32::from_le_bytes(body[0..4].try_into().unwrap()),
            kind: i32::from_le_bytes(body[4..8].try_into().unwrap()),
            payload: body[8..length - 2].to_vec(),
        })
    }

    fn encode(id: i32, kind: i32, body: &[u8]) -> Vec<u8> {
        let length = (PACKET_OVERHEAD + body.len()) as i32;
        let mut buffer = length.to_le_bytes().to_vec();
        buffer.extend_from_slice(&id.to_le_bytes());
        buffer.extend_from_slice(&kind.to_le_bytes());
        buffer.extend_from_slice(body);
        buffer.extend_from_slice(&[0, 0]);
        buffer
    }

    async fn reply<S: AsyncWrite + Unpin>(
        stream: &mut S,
        id: i32,
        kind: i32,
        body: &[u8],
    ) {
        stream.write_all(&encode(id, kind, body)).await.unwrap();
    }

    /// Serves one connection like the Minecraft server: logins check the
    /// password, commands answer with `output`, split into 4096 byte
    /// fragments, and unknown request types get an "Unknown request" reply.
    async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
        mut stream: S,
        output: Vec<u8>,
    ) {
        while let Some(packet) = read_request(&mut stream).await {
            match packet.kind {
                TYPE_LOGIN if packet.payload == PASSWORD.as_bytes() => {
                    reply(&mut stream, packet.id, TYPE_COMMAND, &[]).await;
                }
                TYPE_LOGIN => {
                    reply(&mut stream, AUTH_FAILED_ID, TYPE_COMMAND, &[]).await;
                }
                TYPE_COMMAND if output.is_empty() => {
                    reply(&mut stream, packet.id, TYPE_RESPONSE, &[]).await;
                }
                TYPE_COMMAND => {
                    for fragment in output.chunks(4096) {
                        reply(&mut stream, packet.id, TYPE_RESPONSE, fragment)
                            .await;
                    }
                }
                other => {
                    let message = format!("Unknown request {other:x}");
                    reply(
                        &mut stream,
                        packet.id,
                        TYPE_RESPONSE,
                        message.as_bytes(),
                    )
                    .await;
                }
            }
        }
    }

    async fn answer_like_minecraft<S: AsyncWrite + Unpin>(
        stream: &mut S,
        id: i32,
        output: &[u8],
    ) {
        if output.is_empty() {
            reply(stream, id, TYPE_RESPONSE, &[]).await;
            return;
        }
        for fragment in output.chunks(FRAGMENT_LEN) {
            reply(stream, id, TYPE_RESPONSE, fragment).await;
        }
    }

    /// Serves one connection like the Minecraft server: it reads once per
    /// packet and closes the connection when what it read is not exactly one
    /// well formed packet (the length, the two terminating NULs, a known
    /// type), when a command comes before the login, and when the peer
    /// closes. It is slow to read, so packets that are written back to back
    /// arrive in one read, as they can over a real connection.
    async fn serve_strictly<S: AsyncRead + AsyncWrite + Unpin>(
        mut stream: S,
        output: Vec<u8>,
        commands: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    ) {
        let mut authenticated = false;
        loop {
            tokio::time::sleep(Duration::from_millis(30)).await;
            let mut buffer = [0_u8; 1460];
            let read = match stream.read(&mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(read) => read,
            };
            if read < PACKET_OVERHEAD + 4 {
                return;
            }
            let length = i32::from_le_bytes(buffer[0..4].try_into().unwrap());
            if usize::try_from(length) != Ok(read - 4) {
                return;
            }
            if buffer[read - 2] != 0 || buffer[read - 1] != 0 {
                return;
            }
            let id = i32::from_le_bytes(buffer[4..8].try_into().unwrap());
            let kind = i32::from_le_bytes(buffer[8..12].try_into().unwrap());
            let payload = &buffer[12..read - 2];
            match kind {
                TYPE_LOGIN if payload == PASSWORD.as_bytes() => {
                    authenticated = true;
                    reply(&mut stream, id, TYPE_COMMAND, &[]).await;
                }
                TYPE_LOGIN => {
                    authenticated = false;
                    reply(&mut stream, AUTH_FAILED_ID, TYPE_COMMAND, &[]).await;
                }
                TYPE_COMMAND if authenticated => {
                    let _ = commands.send(payload.to_vec());
                    answer_like_minecraft(&mut stream, id, &output).await;
                }
                TYPE_COMMAND => {
                    reply(&mut stream, AUTH_FAILED_ID, TYPE_RESPONSE, &[])
                        .await;
                }
                _ => return,
            }
        }
    }

    fn spawn_strict_server(
        output: Vec<u8>,
    ) -> (DuplexStream, tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) {
        let (client, server) = duplex(1024 * 1024);
        let (commands, received) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(serve_strictly(server, output, commands));
        (client, received)
    }

    #[tokio::test]
    async fn a_strict_server_accepts_a_login_and_one_command_after_the_other() {
        let (stream, mut received) =
            spawn_strict_server(b"Unknown command".to_vec());
        let mut client = RconClient::login(stream, PASSWORD).await.unwrap();

        assert_eq!(client.command("quit").await.unwrap(), "Unknown command");
        assert_eq!(client.command("list").await.unwrap(), "Unknown command");
        assert_eq!(received.recv().await.unwrap(), b"quit");
        assert_eq!(received.recv().await.unwrap(), b"list");
    }

    #[tokio::test]
    async fn a_strict_server_gets_each_packet_alone_and_the_long_answer_whole()
    {
        let output: Vec<u8> =
            (0..9_000).map(|i| b'a' + (i % 26) as u8).collect();
        let (stream, _received) = spawn_strict_server(output.clone());
        let mut client = RconClient::login(stream, PASSWORD).await.unwrap();

        assert_eq!(client.command("help").await.unwrap().as_bytes(), output);
        assert_eq!(client.command("help").await.unwrap().as_bytes(), output);
    }

    #[tokio::test]
    async fn a_strict_server_answers_an_empty_output_and_a_stop() {
        let (stream, mut received) = spawn_strict_server(Vec::new());
        let mut client = RconClient::login(stream, PASSWORD).await.unwrap();

        assert_eq!(client.command("stop").await.unwrap(), "");
        assert_eq!(received.recv().await.unwrap(), b"stop");
    }

    #[tokio::test]
    async fn a_strict_server_rejects_a_wrong_password() {
        let (stream, _received) = spawn_strict_server(Vec::new());
        let result = RconClient::login(stream, "wrong").await;
        assert!(matches!(result.err(), Some(RconError::AuthFailed)));
    }

    #[tokio::test]
    async fn a_strict_server_closes_on_two_packets_in_one_read() {
        let (mut stream, _received) = spawn_strict_server(b"ok".to_vec());
        let mut two = Vec::new();
        for id in [1_i32, 2] {
            let length = (PACKET_OVERHEAD + PASSWORD.len()) as i32;
            two.extend_from_slice(&length.to_le_bytes());
            two.extend_from_slice(&id.to_le_bytes());
            two.extend_from_slice(&TYPE_LOGIN.to_le_bytes());
            two.extend_from_slice(PASSWORD.as_bytes());
            two.extend_from_slice(&[0, 0]);
        }
        stream.write_all(&two).await.unwrap();

        let mut buffer = [0_u8; 16];
        assert_eq!(stream.read(&mut buffer).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_strict_server_closes_on_a_malformed_packet() {
        for malformed in [
            vec![5, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0],
            vec![11, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, b'p', 1, 1],
            vec![10, 0, 0, 0, 1, 0, 0, 0, 9, 0, 0, 0, 0, 0],
        ] {
            let (mut stream, _received) = spawn_strict_server(Vec::new());
            stream.write_all(&malformed).await.unwrap();
            let mut buffer = [0_u8; 16];
            assert_eq!(stream.read(&mut buffer).await.unwrap(), 0);
        }
    }

    #[tokio::test]
    async fn a_strict_server_through_the_tunnel_runs_stop_and_other_commands() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (commands, mut received) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve_strictly(
                    socket,
                    b"Stopping the server".to_vec(),
                    commands.clone(),
                ));
            }
        });
        let (_server, client) = ssh_client(Behavior::default()).await;
        let stream = open_stream(&client, "127.0.0.1", port).await.unwrap();
        let mut rcon = RconClient::login(stream, PASSWORD).await.unwrap();

        assert_eq!(rcon.command("quit").await.unwrap(), "Stopping the server");
        assert_eq!(rcon.command("stop").await.unwrap(), "Stopping the server");
        assert_eq!(received.recv().await.unwrap(), b"quit");
        assert_eq!(received.recv().await.unwrap(), b"stop");
    }

    fn spawn_server(output: Vec<u8>) -> DuplexStream {
        let (client, server) = duplex(1024 * 1024);
        tokio::spawn(serve(server, output));
        client
    }

    #[tokio::test]
    async fn logs_in_and_runs_a_command() {
        let stream =
            spawn_server(b"There are 0 of a max of 20 players online".to_vec());
        let mut client = RconClient::login(stream, PASSWORD).await.unwrap();

        let output = client.command("list").await.unwrap();
        assert_eq!(output, "There are 0 of a max of 20 players online");
        assert_eq!(client.command("list").await.unwrap(), output);
    }

    #[tokio::test]
    async fn a_command_without_output_returns_an_empty_string() {
        let stream = spawn_server(Vec::new());
        let mut client = RconClient::login(stream, PASSWORD).await.unwrap();
        assert_eq!(client.command("save-all").await.unwrap(), "");
    }

    #[tokio::test]
    async fn reassembles_fragmented_responses() {
        let output: Vec<u8> =
            (0..10_000).map(|i| b'a' + (i % 26) as u8).collect();
        let stream = spawn_server(output.clone());
        let mut client = RconClient::login(stream, PASSWORD).await.unwrap();

        let text = client.command("help").await.unwrap();
        assert_eq!(text.as_bytes(), output.as_slice());
    }

    #[tokio::test]
    async fn keeps_multibyte_characters_split_across_fragments() {
        let mut output = vec![b'x'; 4095];
        output.extend_from_slice("é".as_bytes());
        output.extend_from_slice(b" end");
        let stream = spawn_server(output);
        let mut client = RconClient::login(stream, PASSWORD).await.unwrap();

        assert_eq!(
            client.command("say").await.unwrap(),
            format!("{}é end", "x".repeat(4095))
        );
    }

    #[tokio::test]
    async fn a_wrong_password_is_rejected() {
        let stream = spawn_server(Vec::new());
        let result = RconClient::login(stream, "wrong").await;
        assert!(matches!(result, Err(RconError::AuthFailed)));
    }

    #[tokio::test]
    async fn refuses_commands_the_server_would_reject() {
        let stream = spawn_server(Vec::new());
        let mut client = RconClient::login(stream, PASSWORD).await.unwrap();
        let result = client.command(&"a".repeat(MAX_COMMAND_BYTES + 1)).await;
        assert!(matches!(result, Err(RconError::CommandTooLong)));
        assert!(client.command(&"a".repeat(MAX_COMMAND_BYTES)).await.is_ok());
    }

    #[tokio::test]
    async fn a_dropped_connection_is_reported_as_closed() {
        let (client, mut server) = duplex(1024);
        let login = tokio::spawn(RconClient::login(client, PASSWORD));
        let packet = read_request(&mut server).await.unwrap();
        reply(&mut server, packet.id, TYPE_COMMAND, &[]).await;
        let mut client = login.await.unwrap().unwrap();

        drop(server);
        let result = client.command("list").await;
        assert!(matches!(result, Err(RconError::NotSent)), "{result:?}");
    }

    #[tokio::test]
    async fn a_command_the_server_read_before_it_closed_is_reported_as_closed()
    {
        let (client, mut server) = duplex(1024);
        let login = tokio::spawn(RconClient::login(client, PASSWORD));
        let packet = read_request(&mut server).await.unwrap();
        reply(&mut server, packet.id, TYPE_COMMAND, &[]).await;
        let mut client = login.await.unwrap().unwrap();

        let command = tokio::spawn(async move { client.command("stop").await });
        let received = read_request(&mut server).await.unwrap();
        drop(server);

        assert_eq!(received.kind, TYPE_COMMAND);
        assert_eq!(received.payload, b"stop");
        let result = command.await.unwrap();
        assert!(matches!(result, Err(RconError::Closed)), "{result:?}");
    }

    #[tokio::test]
    async fn a_stop_reaches_the_server_through_the_tunnel_when_it_closes_at_once()
     {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sent, received) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let login = read_request(&mut socket).await.unwrap();
            reply(&mut socket, login.id, TYPE_COMMAND, &[]).await;
            let command = read_request(&mut socket).await.unwrap();
            let _ = sent.send(command.payload);
        });
        let (_server, client) = ssh_client(Behavior::default()).await;
        let stream = open_stream(&client, "127.0.0.1", port).await.unwrap();
        let mut rcon = RconClient::login(stream, PASSWORD).await.unwrap();

        let result = rcon.command("stop").await;

        assert!(matches!(result, Err(RconError::Closed)), "{result:?}");
        assert_eq!(received.await.unwrap(), b"stop");
    }

    #[tokio::test]
    async fn a_fragment_that_arrives_slowly_is_not_cut_off() {
        let (client, mut server) = duplex(1024 * 1024);
        let login = tokio::spawn(RconClient::login(client, PASSWORD));
        let packet = read_request(&mut server).await.unwrap();
        reply(&mut server, packet.id, TYPE_COMMAND, &[]).await;
        let mut client = login.await.unwrap().unwrap();

        let command = tokio::spawn(async move {
            let output = client.command("help").await;
            (output, client)
        });
        let request = read_request(&mut server).await.unwrap();
        reply(
            &mut server,
            request.id,
            TYPE_RESPONSE,
            &[b'a'; FRAGMENT_LEN],
        )
        .await;
        let second = encode(request.id, TYPE_RESPONSE, b"tail");
        server.write_all(&second[..6]).await.unwrap();
        tokio::time::sleep(FRAGMENT_IDLE * 2).await;
        server.write_all(&second[6..]).await.unwrap();

        let (output, mut client) = command.await.unwrap();
        assert_eq!(
            output.unwrap(),
            format!("{}tail", "a".repeat(FRAGMENT_LEN))
        );

        let next = tokio::spawn(async move { client.command("list").await });
        let request = read_request(&mut server).await.unwrap();
        reply(&mut server, request.id, TYPE_RESPONSE, b"next").await;
        assert_eq!(next.await.unwrap().unwrap(), "next");
    }

    #[tokio::test]
    async fn a_short_response_ends_at_once_and_only_the_command_is_sent() {
        let (client, mut server) = duplex(1024);
        let login = tokio::spawn(RconClient::login(client, PASSWORD));
        let packet = read_request(&mut server).await.unwrap();
        reply(&mut server, packet.id, TYPE_COMMAND, &[]).await;
        let mut client = login.await.unwrap().unwrap();

        let command = tokio::spawn(async move {
            let output = client.command("list").await;
            (output, client)
        });
        let packet = read_request(&mut server).await.unwrap();
        reply(&mut server, packet.id, TYPE_RESPONSE, b"output").await;
        let (output, client) = command.await.unwrap();
        assert_eq!(output.unwrap(), "output");

        drop(client);
        assert!(read_request(&mut server).await.is_none());
    }

    async fn spawn_tcp_server(output: Vec<u8>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, output.clone()));
            }
        });
        port
    }

    async fn unused_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    }

    async fn ssh_client(
        behavior: Behavior,
    ) -> (crate::ssh::tests::TestServer, SftpClient) {
        let server = start_server(behavior).await;
        let client = connected_client(&server).await.unwrap();
        (server, client)
    }

    #[tokio::test]
    async fn rcon_runs_through_the_ssh_tunnel() {
        let port = spawn_tcp_server(b"pong".to_vec()).await;
        let (server, client) = ssh_client(Behavior::default()).await;

        let stream = open_stream(&client, "127.0.0.1", port).await.unwrap();
        let mut rcon = RconClient::login(stream, PASSWORD).await.unwrap();
        assert_eq!(rcon.command("ping").await.unwrap(), "pong");
        assert_eq!(
            *server.tunnels.lock(),
            vec![("127.0.0.1".to_owned(), port)]
        );
    }

    #[tokio::test]
    async fn a_refused_tunnel_is_an_error_even_when_the_port_is_open() {
        let port = spawn_tcp_server(b"direct".to_vec()).await;
        let (_server, client) = ssh_client(Behavior {
            allow_tcpip: false,
            ..Behavior::default()
        })
        .await;

        let error = open_stream(&client, "127.0.0.1", port)
            .await
            .err()
            .expect("forwarding is refused");
        assert!(
            matches!(error_kind(error), ErrorKind::SshRconTunnelRefused),
            "the password must not be sent without the tunnel"
        );
    }

    #[tokio::test]
    async fn an_allowed_tunnel_to_a_closed_port_does_not_fall_back() {
        let port = unused_port().await;
        let (_server, client) = ssh_client(Behavior::default()).await;

        let error = open_stream(&client, "127.0.0.1", port)
            .await
            .err()
            .expect("nothing listens on the port");
        assert!(
            matches!(error_kind(error), ErrorKind::SshRconUnreachable(_)),
            "the server is simply not running"
        );
    }
}
