import { invoke } from '@tauri-apps/api/core'

import { progressChannel } from '../progress-channel'
import type { SshTransferProgress } from '../ssh-files/types'
import type {
	SshContent,
	SshContentKind,
	SshContentListMode,
	SshInstallItem,
	SshModpackInstallReport,
	SshModpackInstallRequest,
	SshPackExportCandidate,
	SshPackExportRequest,
	SshPackPreview,
	SshResolvePlan,
	SshResolveRequest,
	SshUpdateItem,
} from './types'

/** Lists the content of a server. Hashing files that are new reports its progress. */
export function listSshContent(
	serverId: string,
	mode: SshContentListMode,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshContent> {
	return invoke('plugin:ssh-content|ssh_content_list', {
		serverId,
		mode,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Switches content on or off as a whole, keeping the side it was meant for. */
export function setSshContentEnabled(
	serverId: string,
	paths: string[],
	enabled: boolean,
): Promise<void> {
	return invoke('plugin:ssh-content|ssh_content_set_enabled', { serverId, paths, enabled })
}

/** Chooses where content is used. Turning both sides off switches it off. */
export function setSshContentSides(
	serverId: string,
	paths: string[],
	server: boolean,
	player: boolean,
): Promise<void> {
	return invoke('plugin:ssh-content|ssh_content_set_sides', { serverId, paths, server, player })
}

export function deleteSshContent(serverId: string, paths: string[]): Promise<void> {
	return invoke('plugin:ssh-content|ssh_content_delete', { serverId, paths })
}

/** Works out which versions to install for a project, with the content it needs. */
export function resolveSshContent(
	serverId: string,
	request: SshResolveRequest,
): Promise<SshResolvePlan> {
	return invoke('plugin:ssh-content|ssh_content_resolve', { serverId, request })
}

/** Installs versions from Modrinth and resolves to the paths of the new files. */
export function installSshContent(
	serverId: string,
	items: SshInstallItem[],
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<string[]> {
	return invoke('plugin:ssh-content|ssh_content_install', {
		serverId,
		items,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Replaces content with other versions of its project. */
export function updateSshContent(
	serverId: string,
	updates: SshUpdateItem[],
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<string[]> {
	return invoke('plugin:ssh-content|ssh_content_update', {
		serverId,
		updates,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Puts files from this computer into the folder of a kind of content. */
export function addSshContentFiles(
	serverId: string,
	kind: SshContentKind,
	sources: string[],
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<string[]> {
	return invoke('plugin:ssh-content|ssh_content_add_files', {
		serverId,
		kind,
		sources,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Lists what the export tree shows inside a folder of the modpack. `null` is the top. */
export function listSshPackExportCandidates(
	serverId: string,
	parent: string | null,
): Promise<SshPackExportCandidate[]> {
	return invoke('plugin:ssh-content|ssh_content_export_candidates', { serverId, parent })
}

/** Writes the content of a server to a `.mrpack` on this computer. */
export function exportSshPack(
	serverId: string,
	request: SshPackExportRequest,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<void> {
	return invoke('plugin:ssh-content|ssh_content_export_pack', {
		serverId,
		request,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Reads what a `.mrpack` on this computer holds. */
export function previewSshPack(path: string): Promise<SshPackPreview> {
	return invoke('plugin:ssh-content|ssh_content_preview_pack', { path })
}

/**
 * Sets a server up from a Modrinth modpack or a `.mrpack`, from scratch: the server is cleared
 * after a safety backup, then its loader and Minecraft version, the server jar when it can be
 * installed, and the content are put on it.
 */
export function installSshModpack(
	serverId: string,
	request: SshModpackInstallRequest,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshModpackInstallReport> {
	return invoke('plugin:ssh-content|ssh_content_install_modpack', {
		serverId,
		request,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Puts a new version of the linked modpack on a server without clearing it. */
export function updateSshModpack(
	serverId: string,
	request: SshModpackInstallRequest,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshModpackInstallReport> {
	return invoke('plugin:ssh-content|ssh_content_update_modpack', {
		serverId,
		request,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Disconnects a server from its modpack. Its content stays as it is. */
export function unlinkSshModpack(serverId: string): Promise<void> {
	return invoke('plugin:ssh-content|ssh_content_unlink_modpack', { serverId })
}
