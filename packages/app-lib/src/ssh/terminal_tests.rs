use super::terminal::{
    TerminalEvent, TerminalSession, TerminalSink, with_text_before_last_line,
};
use super::tests::{Behavior, connected_client, start_server};
use crate::ErrorKind;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;

fn collecting_sink() -> (TerminalSink, Arc<Mutex<Vec<TerminalEvent>>>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = events.clone();
    let sink: TerminalSink = Arc::new(move |event| {
        sink_events.lock().push(event);
        true
    });
    (sink, events)
}

fn output_of(events: &Mutex<Vec<TerminalEvent>>) -> Vec<u8> {
    events
        .lock()
        .iter()
        .filter_map(|event| match event {
            TerminalEvent::Output(bytes) => Some(bytes.clone()),
            TerminalEvent::Closed => None,
        })
        .flatten()
        .collect()
}

async fn until(mut condition: impl FnMut() -> bool) {
    for _ in 0..200 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the condition was not met in time");
}

#[tokio::test]
async fn typed_text_reaches_the_shell_and_its_output_comes_back() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    let channel = client.open_terminal(100, 30).await.unwrap();
    assert_eq!(*server.terminal_size.lock(), Some((100, 30)));

    let session = TerminalSession::start(channel);
    let (sink, events) = collecting_sink();
    session.attach(sink, &[]);
    session.write(b"ls\n").unwrap();

    until(|| output_of(&events).ends_with(b"ls\n")).await;
    assert!(output_of(&events).starts_with(b"$ "));
    assert_eq!(*server.typed.lock(), b"ls\n");
    session.close();
}

#[tokio::test]
async fn a_resize_is_sent_to_the_host() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    let session =
        TerminalSession::start(client.open_terminal(80, 24).await.unwrap());

    session.resize(120, 40).unwrap();

    until(|| *server.terminal_size.lock() == Some((120, 40))).await;
    session.close();
}

#[tokio::test]
async fn a_view_that_comes_back_sees_what_it_missed() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    let session =
        TerminalSession::start(client.open_terminal(80, 24).await.unwrap());
    let (first, first_events) = collecting_sink();
    session.attach(first, &[]);
    until(|| output_of(&first_events).starts_with(b"$ ")).await;

    session.detach();
    session.write(b"while hidden\n").unwrap();
    until(|| server.typed.lock().ends_with(b"while hidden\n")).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    let (second, second_events) = collecting_sink();
    session.attach(second, &[]);
    let seen = output_of(&second_events);
    assert!(seen.starts_with(b"$ "));
    assert!(seen.ends_with(b"while hidden\n"));
    session.close();
}

#[tokio::test]
async fn closing_ends_the_session_and_tells_the_view() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    let session =
        TerminalSession::start(client.open_terminal(80, 24).await.unwrap());
    let (sink, events) = collecting_sink();
    session.attach(sink, &[]);

    session.close();

    until(|| events.lock().contains(&TerminalEvent::Closed)).await;
    until(|| session.is_closed()).await;
    let error = session.write(b"late").unwrap_err();
    assert!(matches!(
        error.downcast_ref::<ErrorKind>(),
        Some(ErrorKind::SshTerminalClosed)
    ));
}

#[tokio::test]
async fn too_much_input_at_once_is_refused() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    let session =
        TerminalSession::start(client.open_terminal(80, 24).await.unwrap());

    assert!(session.write(&vec![b'x'; 70_000]).is_err());
    session.close();
}

#[test]
fn text_is_put_in_front_of_the_prompt_line_only() {
    let kept = b"$ ls\r\nfile\r\n\x1b[32muser@host\x1b[0m:~$ ";
    let shown = with_text_before_last_line(kept, b"-- log --\r\nline\r\n");
    assert_eq!(
        shown,
        b"$ ls\r\nfile\r\n-- log --\r\nline\r\n\x1b[32muser@host\x1b[0m:~$ "
    );
}

#[test]
fn text_goes_before_a_lone_prompt_and_after_a_finished_line() {
    assert_eq!(with_text_before_last_line(b"$ ", b"log\r\n"), b"log\r\n$ ");
    assert_eq!(
        with_text_before_last_line(b"done\r\n", b"log\r\n"),
        b"done\r\nlog\r\n"
    );
    assert_eq!(with_text_before_last_line(b"", b"log\r\n"), b"log\r\n");
}

#[test]
fn nothing_is_added_without_text() {
    let kept = b"a\r\nb";
    assert_eq!(with_text_before_last_line(kept, b""), kept);
}

#[tokio::test]
async fn attaching_with_text_shows_it_before_the_prompt_and_keeps_nothing() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    let channel = client.open_terminal(80, 24).await.unwrap();
    let session = TerminalSession::start(channel);
    let (first, first_events) = collecting_sink();
    session.attach(first, &[]);
    until(|| output_of(&first_events).starts_with(b"$ ")).await;
    session.detach();

    let (second, second_events) = collecting_sink();
    session.attach(second, b"log\r\n");
    assert_eq!(output_of(&second_events), b"log\r\n$ ");
    session.detach();

    let (third, third_events) = collecting_sink();
    session.attach(third, &[]);
    assert_eq!(output_of(&third_events), b"$ ");
    assert_eq!(*server.typed.lock(), b"");
    session.close();
}
