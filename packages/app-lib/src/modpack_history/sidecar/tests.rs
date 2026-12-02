use super::*;
use crate::modpack_history::model::{Area, RecordDetail, RecordKind};

fn identity() -> PackIdentity {
    PackIdentity {
        source: PackSourceKind::Modrinth,
        project_id: Some("AANobbMI".to_owned()),
        pack_name: "Pack".to_owned(),
    }
}

fn record(key: &str) -> Record {
    Record {
        id: crate::modpack_history::model::record_id(
            "h",
            RecordKind::ConfigKeyChanged,
            key,
        ),
        history_id: "h".to_owned(),
        kind: RecordKind::ConfigKeyChanged,
        area: Area::Config,
        target_key: format!("config:config/a.toml#{key}"),
        path: "config/a.toml".to_owned(),
        key_path: Some(key.to_owned()),
        change: None,
        label: key.to_owned(),
        before: Some(RecordValue::text("1")),
        after: Some(RecordValue::secret("hunter2")),
        detail: RecordDetail::default(),
        first_seen: 1,
        modified: 3,
    }
}

fn history() -> SidecarHistory {
    SidecarHistory {
        identity: identity(),
        active: true,
        update_mode: UpdateMode::Manual,
        version: Some(PackVersionInfo::new("v1")),
        records: vec![record("a"), record("b")],
        baseline: None,
    }
}

fn sidecar(revision: u64) -> Sidecar {
    Sidecar {
        format: SIDECAR_FORMAT,
        revision,
        updated_at: DateTime::from_timestamp(0, 0).unwrap(),
        history: Some(history()),
    }
}

fn present(revision: u64) -> RemoteSidecar {
    RemoteSidecar::Present(sidecar(revision))
}

#[test]
fn the_plan_follows_the_rules_of_the_manifest() {
    assert_eq!(
        plan_history_sync(4, false, true, &present(4)),
        SidecarAction::Nothing
    );
    assert_eq!(
        plan_history_sync(0, false, false, &present(1)),
        SidecarAction::Adopt
    );
    assert_eq!(
        plan_history_sync(4, true, true, &present(7)),
        SidecarAction::Rewrite { revision: 8 }
    );
    assert_eq!(
        plan_history_sync(6, false, true, &present(2)),
        SidecarAction::Rewrite { revision: 7 }
    );
    assert_eq!(
        plan_history_sync(6, false, false, &present(2)),
        SidecarAction::Nothing
    );
    assert_eq!(
        plan_history_sync(0, true, true, &RemoteSidecar::Missing),
        SidecarAction::Rewrite { revision: 1 }
    );
    assert_eq!(
        plan_history_sync(3, true, true, &RemoteSidecar::Corrupt),
        SidecarAction::Rewrite { revision: 4 }
    );
    assert_eq!(
        plan_history_sync(0, false, false, &RemoteSidecar::Missing),
        SidecarAction::Nothing
    );
    assert_eq!(
        plan_history_sync(3, true, true, &RemoteSidecar::Unsupported),
        SidecarAction::Nothing
    );
}

#[test]
fn the_payload_hash_ignores_the_baseline_and_the_history_id() {
    let first = history();
    let mut second = history();
    for record in &mut second.records {
        record.history_id = "other".to_owned();
    }
    second.baseline = Some(SidecarBaseline::from(&Snapshot::new(
        PackVersionInfo::new("v1"),
    )));
    assert_eq!(payload_hash(Some(&first)), payload_hash(Some(&second)));
    second.records.pop();
    assert_ne!(payload_hash(Some(&first)), payload_hash(Some(&second)));
    assert_ne!(payload_hash(Some(&first)), payload_hash(None));
}

#[test]
fn reading_validates_and_drops_what_is_invalid() {
    let mut raw = sidecar(5);
    let history = raw.history.as_mut().unwrap();
    history.records.push({
        let mut bad = record("c");
        bad.path = "../outside".to_owned();
        bad
    });
    history.records.push({
        let mut bad = record("d");
        bad.id = "not-a-hash".to_owned();
        bad
    });
    let parsed = parse(&serialize(&raw).unwrap());
    let RemoteSidecar::Present(read) = parsed else {
        panic!("the file is read");
    };
    let records = read.history.unwrap().records;
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|record| matches!(
        record.after,
        Some(RecordValue::Masked { .. })
    )));
    assert!(
        !String::from_utf8(serialize(&raw).unwrap())
            .unwrap()
            .contains("hunter2")
    );

    let mut wrong_site = sidecar(5);
    wrong_site.history.as_mut().unwrap().identity.project_id =
        Some("cf:12".to_owned());
    let RemoteSidecar::Present(read) = parse(&serialize(&wrong_site).unwrap())
    else {
        panic!("the file is read");
    };
    assert!(read.history.is_none());

    let mut file_with_id = sidecar(5);
    let identity = &mut file_with_id.history.as_mut().unwrap().identity;
    identity.source = PackSourceKind::File;
    let RemoteSidecar::Present(read) =
        parse(&serialize(&file_with_id).unwrap())
    else {
        panic!("the file is read");
    };
    assert!(read.history.is_none());
}

#[test]
fn a_newer_format_and_garbage_are_told_apart() {
    let mut newer = sidecar(1);
    newer.format = SIDECAR_FORMAT + 1;
    assert_eq!(
        parse(&serialize(&newer).unwrap()),
        RemoteSidecar::Unsupported
    );
    assert_eq!(parse(b"{ not json"), RemoteSidecar::Corrupt);
    assert_eq!(parse(br#"{"format":1}"#), RemoteSidecar::Corrupt);
}

#[test]
fn an_oversized_history_loses_its_baseline_then_its_oldest_records() {
    let mut big = sidecar(1);
    let history = big.history.as_mut().unwrap();
    let mut baseline = Snapshot::new(PackVersionInfo::new("v1"));
    baseline.insert_file(
        "config/big.txt",
        FileItem::from_text(&"x".repeat(MAX_WRITTEN_BYTES)),
    );
    history.baseline = Some(SidecarBaseline::from(&baseline));
    let bytes = fit_for_writing(big.clone()).unwrap();
    assert!(bytes.len() <= MAX_WRITTEN_BYTES);
    let RemoteSidecar::Present(read) = parse(&bytes) else {
        panic!("the file is read");
    };
    assert!(read.history.unwrap().baseline.is_none());

    let history = big.history.as_mut().unwrap();
    history.baseline = None;
    history.records = (0..9000)
        .map(|index| {
            let mut record = record(&index.to_string());
            record.label = "l".repeat(200);
            record.before = Some(RecordValue::text(&"v".repeat(3000)));
            record.first_seen = index;
            record
        })
        .collect();
    let bytes = fit_for_writing(big).unwrap();
    assert!(bytes.len() <= MAX_WRITTEN_BYTES);
    let RemoteSidecar::Present(read) = parse(&bytes) else {
        panic!("the file is read");
    };
    let kept = read.history.unwrap().records;
    assert!(!kept.is_empty() && kept.len() < 9000);
}

#[test]
fn secrets_never_reach_an_embedded_baseline() {
    let mut snapshot = Snapshot::new(PackVersionInfo::new("v1"));
    snapshot.insert_file("config/a.toml", FileItem::from_text("a = 1\n"));
    snapshot.insert_file(
        "config/b.toml",
        FileItem::from_text("rcon.password = hunter2\n"),
    );
    snapshot.insert_file("config/secrets.toml", FileItem::from_text("x = 1\n"));
    let cleaned = without_secrets(&snapshot);
    assert!(cleaned.files["config/a.toml"].text.is_some());
    assert!(cleaned.files["config/b.toml"].text.is_none());
    assert!(cleaned.files["config/secrets.toml"].text.is_none());
    assert!(!cleaned.complete);
    assert!(baseline_fits(&cleaned));
}
