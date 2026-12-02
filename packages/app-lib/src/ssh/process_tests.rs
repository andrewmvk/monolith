use super::process::{
    PID_FILE, Signal, StartFile, StartProgress, Targets, ensure_start_script,
    find_start_file, launch, launch_script, probe_start, scan, send_signal,
    signal_script, start_script_text, targets,
};
use super::shell::in_directory;
use super::test_sftp::CWD;
use super::tests::{
    Behavior, ExecReply, TestServer, connected_client, start_server,
};
use std::sync::Arc;

fn host_with(
    reply: impl Fn(&str) -> ExecReply + Send + Sync + 'static,
) -> Behavior {
    Behavior {
        exec_script: Some(Arc::new(reply)),
        ..Behavior::default()
    }
}

fn write(server: &TestServer, name: &str, contents: &[u8]) {
    std::fs::write(server.fs.host_path(&format!("{CWD}/{name}")), contents)
        .unwrap();
}

fn read(server: &TestServer, name: &str) -> Vec<u8> {
    std::fs::read(server.fs.host_path(&format!("{CWD}/{name}"))).unwrap()
}

#[tokio::test]
async fn the_start_file_is_the_best_one_in_the_server_folder() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    assert_eq!(find_start_file(&client).await.unwrap(), None);

    write(&server, "server.jar", b"jar");
    assert_eq!(
        find_start_file(&client).await.unwrap(),
        Some(StartFile::Jar("server.jar".into()))
    );

    write(&server, "fabric-server-launch.jar", b"jar");
    assert_eq!(
        find_start_file(&client).await.unwrap(),
        Some(StartFile::Jar("fabric-server-launch.jar".into()))
    );

    write(&server, "run.sh", b"#!/bin/sh");
    write(&server, "start.sh", b"#!/bin/sh");
    assert_eq!(
        find_start_file(&client).await.unwrap(),
        Some(StartFile::Script("start.sh".into()))
    );
}

#[tokio::test]
async fn a_folder_named_like_a_start_file_does_not_count() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    std::fs::create_dir(server.fs.host_path(&format!("{CWD}/start.sh")))
        .unwrap();

    assert_eq!(find_start_file(&client).await.unwrap(), None);
}

#[tokio::test]
async fn launching_runs_the_detached_launcher_in_the_server_folder() {
    let server = start_server(host_with(|_| ExecReply::ok(""))).await;
    let client = connected_client(&server).await.unwrap();
    let start = StartFile::Script("start.sh".into());

    launch(&client, &start).await.unwrap();

    assert_eq!(
        *server.executed.lock(),
        [in_directory(CWD, &launch_script(&start))]
    );
}

#[tokio::test]
async fn the_scan_finds_the_pid_file_process_and_java_in_the_folder() {
    let server = start_server(host_with(|command| {
        assert!(command.contains(PID_FILE));
        ExecReply::ok(
            "PID 10\nPROC 10 sh start.sh\nPROC 11 /usr/bin/java -jar server.jar nogui\n",
        )
    }))
    .await;
    let client = connected_client(&server).await.unwrap();

    let found = targets(&client).await.unwrap();

    assert_eq!(
        found,
        Targets {
            group: Some(10),
            java: vec![11],
        }
    );
    assert_eq!(scan(&client).await.unwrap().processes.len(), 2);
}

#[tokio::test]
async fn nothing_is_running_when_the_scan_prints_nothing() {
    let server = start_server(host_with(|_| ExecReply::ok(""))).await;
    let client = connected_client(&server).await.unwrap();

    assert!(!targets(&client).await.unwrap().is_running());
}

#[tokio::test]
async fn signals_go_only_to_the_matched_processes() {
    let server = start_server(host_with(|_| ExecReply::ok(""))).await;
    let client = connected_client(&server).await.unwrap();
    let matched = Targets {
        group: Some(10),
        java: vec![11],
    };

    send_signal(&client, Signal::Term, &matched).await.unwrap();
    send_signal(&client, Signal::Kill, &matched).await.unwrap();
    send_signal(&client, Signal::Kill, &Targets::default())
        .await
        .unwrap();

    assert_eq!(
        *server.executed.lock(),
        [
            in_directory(CWD, &signal_script(Signal::Term, &matched)),
            in_directory(CWD, &signal_script(Signal::Kill, &matched)),
        ]
    );
}

#[tokio::test]
async fn the_start_probe_reads_the_process_and_the_end_of_the_output() {
    let server = start_server(host_with(|command| {
        assert!(command.contains(PID_FILE));
        ExecReply::ok(
            "MONOLITH-OUTPUT
Loading libraries
You need to agree to the EULA
",
        )
    }))
    .await;
    let client = connected_client(&server).await.unwrap();

    let probe = probe_start(&client).await.unwrap();

    assert_eq!(
        probe.progress(),
        StartProgress::Exited {
            output: "Loading libraries
You need to agree to the EULA"
                .to_owned()
        }
    );
}

#[tokio::test]
async fn a_start_script_is_written_with_the_java_command_and_made_executable() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();

    assert!(
        ensure_start_script(&client, "fabric-server-launch.jar")
            .await
            .unwrap()
    );

    assert_eq!(
        read(&server, "start.sh"),
        start_script_text("fabric-server-launch.jar").into_bytes()
    );
    assert_eq!(server.fs.mode("/srv/minecraft/start.sh"), Some(0o755));
}

#[tokio::test]
async fn an_existing_start_script_is_never_overwritten() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    write(&server, "start.sh", b"my own script");

    assert!(!ensure_start_script(&client, "server.jar").await.unwrap());

    assert_eq!(read(&server, "start.sh"), b"my own script");
}
