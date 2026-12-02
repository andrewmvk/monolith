//! The requests the frontend sends, as the frontend builds them. A field
//! that is named differently on the two sides fails here instead of when a
//! user installs something.
use super::{
    ExportRequest, ImportRequest, InstallItem, ModpackInstallRequest,
    ModpackSourceRequest, ReplaceContent, ResolveRequest, UpdateItem,
};
use modrinth_content_management::ContentType;
use serde_json::json;

#[test]
fn install_items_use_the_names_of_the_frontend() {
    let items: Vec<InstallItem> = serde_json::from_value(json!([
        { "project_id": "AANobbMI", "version_id": "tFw0iWAk" },
        { "project_id": "P7dR8mSH", "version_id": "xyz12345" },
    ]))
    .unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].project_id, "AANobbMI");
    assert_eq!(items[1].version_id, "xyz12345");
}

#[test]
fn install_items_in_camel_case_are_rejected() {
    let result: Result<InstallItem, _> = serde_json::from_value(
        json!({ "projectId": "AANobbMI", "versionId": "tFw0iWAk" }),
    );
    assert!(result.is_err());
}

#[test]
fn update_items_carry_a_path_and_a_version() {
    let updates: Vec<UpdateItem> = serde_json::from_value(json!([
        { "path": "mods/sodium.jar", "version_id": "tFw0iWAk" },
    ]))
    .unwrap();
    assert_eq!(updates[0].path, "mods/sodium.jar");
    assert_eq!(updates[0].version_id, "tFw0iWAk");
}

#[test]
fn resolve_requests_accept_the_preferences_the_frontend_sends() {
    let request: ResolveRequest = serde_json::from_value(json!({
        "project_id": "AANobbMI",
        "version_id": "tFw0iWAk",
        "content_type": "datapack",
        "selected": { "game_versions": ["1.21.1"], "loaders": ["fabric"] },
        "existing_project_ids": ["P7dR8mSH"],
    }))
    .unwrap();
    assert_eq!(request.content_type, ContentType::DataPack);
    assert_eq!(request.selected.loaders, vec!["fabric"]);
    assert_eq!(request.existing_project_ids, vec!["P7dR8mSH"]);

    let minimal: ResolveRequest = serde_json::from_value(json!({
        "project_id": "AANobbMI",
        "content_type": "mod",
    }))
    .unwrap();
    assert_eq!(minimal.version_id, None);
    assert!(minimal.selected.game_versions.is_empty());
}

#[test]
fn modpack_requests_accept_both_sources() {
    let modrinth: ModpackInstallRequest = serde_json::from_value(json!({
        "source": {
            "type": "modrinth",
            "project_id": "AANobbMI",
            "version_id": "tFw0iWAk",
        },
        "replace": "modpack",
        "install_server": true,
    }))
    .unwrap();
    assert_eq!(modrinth.replace, ReplaceContent::Modpack);
    assert!(matches!(
        modrinth.source,
        ModpackSourceRequest::Modrinth { .. }
    ));

    let file: ModpackInstallRequest = serde_json::from_value(json!({
        "source": { "type": "file", "path": "C:/packs/pack.mrpack" },
        "replace": "all",
        "install_server": false,
    }))
    .unwrap();
    assert!(matches!(file.source, ModpackSourceRequest::File { .. }));
    assert!(!file.install_server);
}

#[test]
fn pack_requests_accept_the_shapes_of_the_frontend() {
    let export: ExportRequest = serde_json::from_value(json!({
        "destination": "C:/packs/out.mrpack",
        "included": ["mods/sodium.jar"],
        "excluded": [],
        "name": null,
        "version_id": null,
        "summary": null,
    }))
    .unwrap();
    assert_eq!(export.included, vec!["mods/sodium.jar"]);

    let import: ImportRequest = serde_json::from_value(json!({
        "path": "C:/packs/in.mrpack",
        "include_files": true,
    }))
    .unwrap();
    assert!(import.include_files);
}
