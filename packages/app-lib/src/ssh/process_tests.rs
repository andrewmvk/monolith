use super::install::installer::Installer;
use super::install::start_script::InstallerScript;
#[cfg(unix)]
use super::process::scan_script;
use super::process::{
    PID_FILE, Signal, StartFile, StartProgress, StartScript, StartSearch,
    Targets, ensure_script, ensure_start_script, find_start_file, launch,
    launch_script, probe_start, scan, send_signal, signal_script,
    start_script_text, targets,
};
use super::shell::in_directory;
use super::test_sftp::CWD;
use super::tests::{
    Behavior, ExecReply, TestServer, connected_client, error_kind, start_server,
};
use crate::ErrorKind;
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
    assert_eq!(
        find_start_file(&client).await.unwrap(),
        StartSearch::Nothing
    );

    write(&server, "server.jar", b"jar");
    assert_eq!(
        find_start_file(&client).await.unwrap(),
        StartSearch::Found(StartFile::Jar("server.jar".into()))
    );

    write(&server, "fabric-server-launch.jar", b"jar");
    assert_eq!(
        find_start_file(&client).await.unwrap(),
        StartSearch::Found(StartFile::Jar("fabric-server-launch.jar".into()))
    );

    write(&server, "run.sh", b"#!/bin/sh");
    write(&server, "start.sh", b"#!/bin/sh");
    assert_eq!(
        find_start_file(&client).await.unwrap(),
        StartSearch::Found(StartFile::Script("start.sh".into()))
    );
}

#[tokio::test]
async fn a_folder_named_like_a_start_file_does_not_count() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    std::fs::create_dir(server.fs.host_path(&format!("{CWD}/start.sh")))
        .unwrap();

    assert_eq!(
        find_start_file(&client).await.unwrap(),
        StartSearch::Nothing
    );
}

#[tokio::test]
async fn a_lone_hand_downloaded_jar_is_the_start_file() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    write(&server, "paper-1.21.1-123.jar", b"jar");
    write(&server, "forge-1.20.1-47.2.0-installer.jar", b"jar");

    assert_eq!(
        find_start_file(&client).await.unwrap(),
        StartSearch::Found(StartFile::Jar("paper-1.21.1-123.jar".into()))
    );
}

#[tokio::test]
async fn a_folder_with_only_an_installer_says_so() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    write(&server, "neoforge-21.1.268-installer.jar", b"jar");

    assert_eq!(
        find_start_file(&client).await.unwrap(),
        StartSearch::InstallerOnly("neoforge-21.1.268-installer.jar".into())
    );
}

#[tokio::test]
async fn a_script_that_exits_with_an_error_fails_with_what_it_printed() {
    let server = start_server(host_with(|_| {
        ExecReply::exiting(127, "sh: command not found")
    }))
    .await;
    let client = connected_client(&server).await.unwrap();

    match error_kind(targets(&client).await.unwrap_err()) {
        ErrorKind::SshCommandFailed { code, output } => {
            assert_eq!(code, 127);
            assert_eq!(output, "sh: command not found");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert!(
        launch(&client, &StartFile::Script("start.sh".into()))
            .await
            .is_err()
    );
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
async fn a_start_script_monolith_wrote_follows_a_changed_jar() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    write(
        &server,
        "start.sh",
        start_script_text("server.jar").as_bytes(),
    );

    assert!(
        ensure_start_script(&client, "fabric-server-launch.jar")
            .await
            .unwrap()
    );
    assert_eq!(
        read(&server, "start.sh"),
        start_script_text("fabric-server-launch.jar").into_bytes()
    );

    assert!(
        !ensure_start_script(&client, "fabric-server-launch.jar")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn an_edited_start_script_is_never_replaced_for_another_jar() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    let edited = start_script_text("server.jar").replace("java", "java -Xmx4G");
    write(&server, "start.sh", edited.as_bytes());

    assert!(
        !ensure_start_script(&client, "fabric-server-launch.jar")
            .await
            .unwrap()
    );

    assert_eq!(read(&server, "start.sh"), edited.into_bytes());
}

#[tokio::test]
async fn an_existing_start_script_is_never_overwritten() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    write(&server, "start.sh", b"my own script");

    assert!(!ensure_start_script(&client, "server.jar").await.unwrap());

    assert_eq!(read(&server, "start.sh"), b"my own script");
}

fn neoforge_script(version: &str) -> StartScript {
    StartScript::Installer(
        InstallerScript::new(
            Installer::NeoForge,
            "1.21.1",
            version,
            &format!("neoforge-{version}-installer.jar"),
        )
        .unwrap(),
    )
}

#[tokio::test]
async fn an_installer_script_is_written_executable_with_unix_line_endings() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    let script = neoforge_script("21.1.268");

    assert!(ensure_script(&client, &script).await.unwrap());

    let written = read(&server, "start.sh");
    assert_eq!(written, script.text().into_bytes());
    assert!(!written.contains(&b'\r'));
    assert_eq!(server.fs.mode("/srv/minecraft/start.sh"), Some(0o755));
}

#[tokio::test]
async fn an_installer_script_follows_a_new_loader_version_but_not_an_edit() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    write(
        &server,
        "start.sh",
        neoforge_script("21.1.200").text().as_bytes(),
    );

    let newer = neoforge_script("21.1.268");
    assert!(ensure_script(&client, &newer).await.unwrap());
    assert_eq!(read(&server, "start.sh"), newer.text().into_bytes());
    assert!(!ensure_script(&client, &newer).await.unwrap());

    let edited = newer.text().replace("nogui", "nogui --universe worlds");
    write(&server, "start.sh", edited.as_bytes());
    assert!(
        !ensure_script(&client, &neoforge_script("21.1.300"))
            .await
            .unwrap()
    );
    assert_eq!(read(&server, "start.sh"), edited.into_bytes());
}

#[tokio::test]
async fn a_start_script_of_the_owner_is_kept_when_an_installer_arrives() {
    let server = start_server(Behavior::default()).await;
    let client = connected_client(&server).await.unwrap();
    write(
        &server,
        "start.sh",
        b"#!/bin/sh\r\nexec java -jar mine.jar\r\n",
    );

    assert!(
        !ensure_script(&client, &neoforge_script("21.1.268"))
            .await
            .unwrap()
    );
    assert_eq!(
        read(&server, "start.sh"),
        b"#!/bin/sh\r\nexec java -jar mine.jar\r\n"
    );
}

#[cfg(unix)]
#[test]
fn the_scan_is_valid_shell_and_finds_nothing_in_an_empty_folder() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join(".monolith")).unwrap();
    std::fs::write(folder.path().join(PID_FILE), "not a pid\n").unwrap();

    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(scan_script())
        .current_dir(folder.path())
        .output()
        .unwrap();

    assert!(output.status.success());
    assert!(output.stdout.is_empty(), "{:?}", output.stdout);
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
}

#[cfg(unix)]
#[test]
fn the_scan_drops_a_pid_file_that_does_not_lead_to_the_server() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join(".monolith")).unwrap();
    let mut other = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    std::fs::write(folder.path().join(PID_FILE), format!("{}\n", other.id()))
        .unwrap();

    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(scan_script())
        .current_dir(folder.path())
        .output()
        .unwrap();
    other.kill().unwrap();
    other.wait().unwrap();

    assert!(output.status.success());
    assert!(output.stdout.is_empty(), "{:?}", output.stdout);
    assert!(!folder.path().join(PID_FILE).exists());
}
