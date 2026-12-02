import { invoke } from '@tauri-apps/api/core'

import { progressChannel } from '../progress-channel'
import type { SshTransferProgress } from '../ssh-files/types'
import type {
	ConfigChoices,
	ConfigPlan,
	ConfigReport,
	ConfigReview,
	InviteCheck,
	InviteLink,
	InvitePreview,
	InviteState,
	PublishReport,
} from './types'

/** Reads the invite in a file, or resolves to `null` when it is a plain modpack. */
export function readServerInvite(path: string): Promise<InvitePreview | null> {
	return invoke('plugin:server-invites|server_invite_read', { path })
}

/** Records that an instance was made from, or updated to, an invite that was read. */
export function linkServerInvite(instanceId: string, stagedPath: string): Promise<InviteLink> {
	return invoke('plugin:server-invites|server_invite_link', { instanceId, stagedPath })
}

export function getServerInvite(instanceId: string): Promise<InviteLink | null> {
	return invoke('plugin:server-invites|server_invite_get', { instanceId })
}

/** The content of the instance that the owner's server needs too, as paths in the instance. */
export function getServerInviteServerSidePaths(instanceId: string): Promise<string[]> {
	return invoke('plugin:server-invites|server_invite_server_side_paths', { instanceId })
}

export function listServerInvites(): Promise<InviteLink[]> {
	return invoke('plugin:server-invites|server_invite_list')
}

export function setServerInviteAutoUpdate(instanceId: string, autoUpdate: boolean): Promise<void> {
	return invoke('plugin:server-invites|server_invite_set_auto_update', { instanceId, autoUpdate })
}

/**
 * Looks at the update link of an invite and resolves to what it found: the newest published
 * revision, and the update when it is newer. A `background` check leaves invites alone that were
 * looked at recently; one made for Play does not.
 */
export function checkServerInviteUpdate(
	instanceId: string,
	background: boolean,
): Promise<InviteCheck> {
	return invoke('plugin:server-invites|server_invite_check_update', { instanceId, background })
}

export function getServerInviteState(serverId: string): Promise<InviteState> {
	return invoke('plugin:server-invites|server_invite_state', { serverId })
}

/** Writes an invite for a server to a file. */
export function createServerInvite(
	serverId: string,
	destination: string,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<void> {
	return invoke('plugin:server-invites|server_invite_create', {
		serverId,
		destination,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Makes the owner's own copy of the pack of a server and reads it as an invite. */
export function stageOwnServerInvite(
	serverId: string,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<InvitePreview> {
	return invoke('plugin:server-invites|server_invite_stage_own', {
		serverId,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Publishes the content of a server now as the update of its invite. */
export function publishServerUpdate(
	serverId: string,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<PublishReport> {
	return invoke('plugin:server-invites|server_invite_publish', {
		serverId,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Asks the update service to keep what the server published, when it was not asked for a week. */
export function refreshServerPublication(serverId: string): Promise<void> {
	return invoke('plugin:server-invites|server_invite_refresh', { serverId })
}

export function getServerConfigCandidates(serverId: string): Promise<ConfigReview> {
	return invoke('plugin:server-invites|server_invite_config_candidates', { serverId })
}

export function saveServerConfigSelection(serverId: string, selected: string[]): Promise<void> {
	return invoke('plugin:server-invites|server_invite_config_save', { serverId, selected })
}

export function getServerInviteConfigPlan(instanceId: string): Promise<ConfigPlan | null> {
	return invoke('plugin:server-invites|server_invite_config_plan', { instanceId })
}

export function applyServerInviteConfig(
	instanceId: string,
	bundle: string,
	choices: ConfigChoices,
): Promise<ConfigReport> {
	return invoke('plugin:server-invites|server_invite_config_apply', {
		instanceId,
		bundle,
		choices,
	})
}
