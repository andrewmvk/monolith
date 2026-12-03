import { invoke } from '@tauri-apps/api/core'

import { progressChannel } from '../progress-channel'
import type { SshModpackInstallReport } from '../ssh-content/types'
import type { SshTransferProgress } from '../ssh-files/types'
import type {
	InstanceUpdateOutcome,
	InstanceUpdateRequest,
	ModpackOwner,
	ModpackOwnerHistory,
	ModpackUpdateCheck,
	ModpackUpdateMode,
	ModpackUpdatePreview,
	ModpackUpdateSource,
	ServerUpdateRequest,
	UndoResult,
} from './types'

export function getModpackHistory(owner: ModpackOwner): Promise<ModpackOwnerHistory> {
	return invoke('plugin:modpack-history|modpack_history_get', { owner })
}

export function refreshModpackHistory(owner: ModpackOwner): Promise<ModpackOwnerHistory> {
	return invoke('plugin:modpack-history|modpack_history_refresh', { owner })
}

export function setModpackUpdateMode(owner: ModpackOwner, mode: ModpackUpdateMode): Promise<void> {
	return invoke('plugin:modpack-history|modpack_history_set_update_mode', { owner, mode })
}

export function checkModpackUpdate(owner: ModpackOwner): Promise<ModpackUpdateCheck> {
	return invoke('plugin:modpack-history|modpack_history_check_update', { owner })
}

export function previewModpackUpdate(
	owner: ModpackOwner,
	source: ModpackUpdateSource,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<ModpackUpdatePreview | null> {
	return invoke('plugin:modpack-history|modpack_history_preview_update', {
		owner,
		source,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

export function applyServerModpackUpdate(
	serverId: string,
	request: ServerUpdateRequest,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshModpackInstallReport> {
	return invoke('plugin:modpack-history|modpack_history_apply_server_update', {
		serverId,
		request,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

export function applyInstanceModpackUpdate(
	instanceId: string,
	request: InstanceUpdateRequest,
): Promise<InstanceUpdateOutcome> {
	return invoke('plugin:modpack-history|modpack_history_apply_instance_update', {
		instanceId,
		request,
	})
}

export function undoModpackChange(
	owner: ModpackOwner,
	recordId: string,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<UndoResult> {
	return invoke('plugin:modpack-history|modpack_history_undo', {
		owner,
		recordId,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}
