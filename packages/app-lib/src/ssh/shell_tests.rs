use super::exec::ExecLimits;
use super::shell::{in_directory, run_script};
use super::test_sftp::CWD;
use super::tests::{
    Behavior, ExecReply, ExecScript, connected_client, error_kind, start_server,
};
use crate::ErrorKind;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn script(
    reply: impl Fn(&str) -> ExecReply + Send + Sync + 'static,
) -> Option<ExecScript> {
    Some(Arc::new(reply))
}

fn quick(timeout_ms: u64, max_output_bytes: usize) -> ExecLimits {
    ExecLimits {
        timeout: Duration::from_millis(timeout_ms),
        max_output_bytes,
    }
}

#[tokio::test]
async fn a_command_returns_its_output_and_exit_code() {
    let server = start_server(Behavior {
        exec_script: script(|_| ExecReply::exiting(3, "hello\nworld\n")),
        ..Behavior::default()
    })
    .await;
    let client = connected_client(&server).await.unwrap();

    let output = client
        .exec("anything", ExecLimits::PROBE, &CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(output.exit_code, Some(3));
    assert_eq!(output.text(), "hello\nworld\n");
    assert!(!output.truncated);
    assert_ne!(output.exit_code, Some(0));
}

#[tokio::test]
async fn only_the_end_of_a_long_output_is_kept() {
    let long = format!("{}END", "x".repeat(5000));
    let server = start_server(Behavior {
        exec_script: script(move |_| ExecReply::ok(&long)),
        ..Behavior::default()
    })
    .await;
    let client = connected_client(&server).await.unwrap();

    let output = client
        .exec("noisy", quick(5000, 100), &CancellationToken::new())
        .await
        .unwrap();

    assert!(output.truncated);
    assert_eq!(output.bytes.len(), 100);
    assert!(output.text().ends_with("xxxEND"));
}

#[tokio::test]
async fn a_command_that_never_ends_times_out() {
    let server = start_server(Behavior {
        exec_script: script(|_| ExecReply::hanging()),
        ..Behavior::default()
    })
    .await;
    let client = connected_client(&server).await.unwrap();

    let error = client
        .exec("sleep 999", quick(300, 1024), &CancellationToken::new())
        .await
        .unwrap_err();

    assert!(matches!(
        error_kind(error),
        ErrorKind::SshExecTimedOut { .. }
    ));
}

#[tokio::test]
async fn a_cancelled_command_stops_waiting() {
    let server = start_server(Behavior {
        exec_script: script(|_| ExecReply::hanging()),
        ..Behavior::default()
    })
    .await;
    let client = connected_client(&server).await.unwrap();
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        trigger.cancel();
    });

    let error = client
        .exec("sleep 999", quick(10_000, 1024), &cancel)
        .await
        .unwrap_err();

    assert!(matches!(error_kind(error), ErrorKind::SshCancelled));
}

#[tokio::test]
async fn a_host_that_refuses_commands_says_so() {
    let server = start_server(Behavior {
        allow_exec: false,
        ..Behavior::default()
    })
    .await;
    let client = connected_client(&server).await.unwrap();

    let error = client
        .exec("true", ExecLimits::PROBE, &CancellationToken::new())
        .await
        .unwrap_err();

    assert!(matches!(error_kind(error), ErrorKind::SshExecUnavailable));
}

#[tokio::test]
async fn scripts_run_in_the_server_folder_through_sh() {
    let server = start_server(Behavior {
        exec_script: script(|_| ExecReply::ok("")),
        ..Behavior::default()
    })
    .await;
    let client = connected_client(&server).await.unwrap();

    run_script(
        &client,
        "./start.sh",
        ExecLimits::PROBE,
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!(*server.executed.lock(), [in_directory(CWD, "./start.sh")]);
}

#[tokio::test]
async fn a_timeout_reports_what_the_command_printed_so_far() {
    let server = start_server(Behavior {
        exec_script: script(|_| {
            ExecReply::hanging_after("starting up\nstill going\n")
        }),
        ..Behavior::default()
    })
    .await;
    let client = connected_client(&server).await.unwrap();

    let error = client
        .exec("./start.sh", quick(400, 1024), &CancellationToken::new())
        .await
        .unwrap_err();

    match error_kind(error) {
        ErrorKind::SshExecTimedOut { output, .. } => {
            assert_eq!(output, "starting up\nstill going");
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn a_command_that_exits_at_once_ends_the_wait_with_its_exit_status() {
    let server = start_server(Behavior {
        exec_script: script(|_| ExecReply::exiting(7, "")),
        ..Behavior::default()
    })
    .await;
    let client = connected_client(&server).await.unwrap();

    let started = std::time::Instant::now();
    let output = client
        .exec("true", ExecLimits::PROBE, &CancellationToken::new())
        .await
        .unwrap();

    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(output.exit_code, Some(7));
    assert!(output.bytes.is_empty());
}
