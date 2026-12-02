use crate::api::Result;
use theseus::curseforge_content::{
    CurseForgeCategory, CurseForgeFile, CurseForgeProject,
    CurseForgeSearchRequest, CurseForgeSearchResult, PreparedModpackFile,
};

/// CurseForge is a source of content next to Modrinth. The API key is part
/// of the build and never reaches the frontend: all it can ask is whether
/// there is one.
pub fn init<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("curseforge")
        .invoke_handler(tauri::generate_handler![
            curseforge_available,
            curseforge_search,
            curseforge_get_project,
            curseforge_get_description,
            curseforge_get_files,
            curseforge_get_files_by_ids,
            curseforge_get_categories,
            curseforge_prepare_modpack,
        ])
        .build()
}

/// Whether this build has what it takes to use CurseForge.
#[tauri::command]
pub fn curseforge_available() -> bool {
    theseus::curseforge_content::available()
}

#[tauri::command]
pub async fn curseforge_search(
    request: CurseForgeSearchRequest,
) -> Result<CurseForgeSearchResult> {
    Ok(theseus::curseforge_content::search(request).await?)
}

#[tauri::command]
pub async fn curseforge_get_project(
    project_id: &str,
) -> Result<CurseForgeProject> {
    Ok(theseus::curseforge_content::get_project(project_id).await?)
}

#[tauri::command]
pub async fn curseforge_get_description(project_id: &str) -> Result<String> {
    Ok(theseus::curseforge_content::get_description(project_id).await?)
}

#[tauri::command]
pub async fn curseforge_get_files(
    project_id: &str,
    game_version: Option<String>,
) -> Result<Vec<CurseForgeFile>> {
    Ok(
        theseus::curseforge_content::get_files(project_id, game_version)
            .await?,
    )
}

#[tauri::command]
pub async fn curseforge_get_categories(
    project_type: &str,
) -> Result<Vec<CurseForgeCategory>> {
    Ok(theseus::curseforge_content::get_categories(project_type).await?)
}

/// Downloads a modpack and the files it lists and writes the pack the
/// install-from-file command reads. Files that can only be downloaded from
/// CurseForge itself are returned for the user to add by hand.
#[tauri::command]
pub async fn curseforge_prepare_modpack(
    project_id: &str,
    version_id: &str,
) -> Result<PreparedModpackFile> {
    Ok(
        theseus::curseforge_content::prepare_modpack(project_id, version_id)
            .await?,
    )
}

#[tauri::command]
pub async fn curseforge_get_files_by_ids(
    file_ids: Vec<String>,
) -> Result<Vec<CurseForgeFile>> {
    Ok(theseus::curseforge_content::get_files_by_ids(&file_ids).await?)
}
