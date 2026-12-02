import { invoke } from '@tauri-apps/api/core'

import type {
	CurseForgeCategory,
	CurseForgeFile,
	CurseForgeProject,
	CurseForgeProjectType,
	CurseForgeSearchRequest,
	CurseForgeSearchResult,
	PreparedCurseForgeModpack,
} from './types'

/** Whether this build has an API key for CurseForge. The key itself never reaches the frontend. */
export function curseforgeAvailable(): Promise<boolean> {
	return invoke('plugin:curseforge|curseforge_available')
}

export function searchCurseForge(
	request: CurseForgeSearchRequest,
): Promise<CurseForgeSearchResult> {
	return invoke('plugin:curseforge|curseforge_search', { request })
}

export function getCurseForgeProject(projectId: string): Promise<CurseForgeProject> {
	return invoke('plugin:curseforge|curseforge_get_project', { projectId })
}

/** The description of a project as HTML that has not been cleaned. */
export function getCurseForgeDescription(projectId: string): Promise<string> {
	return invoke('plugin:curseforge|curseforge_get_description', { projectId })
}

export function getCurseForgeFiles(projectId: string): Promise<CurseForgeFile[]> {
	return invoke('plugin:curseforge|curseforge_get_files', { projectId, gameVersion: null })
}

export function getCurseForgeCategories(
	projectType: CurseForgeProjectType,
): Promise<CurseForgeCategory[]> {
	return invoke('plugin:curseforge|curseforge_get_categories', { projectType })
}

/**
 * Downloads a modpack and the files it lists, and writes the pack the install-from-file command
 * reads. Files that can only be downloaded from CurseForge itself are listed for the user to add.
 */
export function prepareCurseForgeModpack(
	projectId: string,
	versionId: string,
): Promise<PreparedCurseForgeModpack> {
	return invoke('plugin:curseforge|curseforge_prepare_modpack', { projectId, versionId })
}

/** Files by their prefixed ids, whatever project they belong to. */
export function getCurseForgeFilesByIds(fileIds: string[]): Promise<CurseForgeFile[]> {
	return invoke('plugin:curseforge|curseforge_get_files_by_ids', { fileIds })
}
