import { invoke } from '@tauri-apps/api/core'

import type { InstallJobSnapshot } from '@/generated/app-events/InstallJobSnapshot'

import { progressChannel } from '../progress-channel'
import type { SshTransferProgress } from '../ssh-files/types'
import type {
	ConfigChoices,
	ConfigPlan,
	ConfigReport,
	InviteCheck,
	InviteExport,
	InviteLink,
	InvitePreview,
	InviteState,
	PublishReport,
} from './types'

/** Reads the invite in a file, or resolves to `null` when it is a plain modpack. */
export function readServerInvite(path: string): Promise<InvitePreview | null> {
	return invoke('plugin:server-invites|server_invite_read', { path })
}

/**
 * Makes a staged invite ready to be installed. For a new instance this downloads the modpack the
 * invite is built on, which takes a while. For one that exists it works out what changes.
 */
export function prepareServerInvite(stagedPath: string): Promise<string> {
	return invoke('plugin:server-invites|server_invite_prepare', { stagedPath })
}

/** Records that an instance was made from, or updated to, an invite that was read. */
export function linkServerInvite(instanceId: string, stagedPath: string): Promise<InviteLink> {
	return invoke('plugin:server-invites|server_invite_link', { instanceId, stagedPath })
}

export function getServerInvite(instanceId: string): Promise<InviteLink | null> {
	return invoke('plugin:server-invites|server_invite_get', { instanceId })
}

/**
 * Puts the update pack of a check on the instance. What the player changed in the content (mods
 * removed, disabled or added) is kept when the instance has a change history.
 */
export function installServerInviteUpdate(
	instanceId: string,
	stagedPath: string,
): Promise<InstallJobSnapshot> {
	return invoke('plugin:server-invites|server_invite_install_update', { instanceId, stagedPath })
}

/** The content of the instance that the owner's server needs too, as paths in the instance. */
export function getServerInviteServerSidePaths(instanceId: string): Promise<string[]> {
	return invoke('plugin:server-invites|server_invite_server_side_paths', { instanceId })
}

export function setServerInviteAutoUpdate(instanceId: string, autoUpdate: boolean): Promise<void> {
	return invoke('plugin:server-invites|server_invite_set_auto_update', { instanceId, autoUpdate })
}

/**
 * Looks at the update link of an invite and resolves to what it found: the newest published
 * revision, and the update when it is newer.
 */
export function checkServerInviteUpdate(instanceId: string): Promise<InviteCheck> {
	return invoke('plugin:server-invites|server_invite_check_update', { instanceId })
}

/** Works out the change to a newer revision, once the player confirmed it, so it can be installed. */
export function prepareServerInviteUpdate(
	instanceId: string,
	revision: number,
): Promise<InvitePreview> {
	return invoke('plugin:server-invites|server_invite_prepare_update', { instanceId, revision })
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
): Promise<InviteExport> {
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

/** Which of `paths` of a server players can be given, and whether they are. */
export function getServerConfigSharing(
	serverId: string,
	paths: string[],
): Promise<Record<string, boolean>> {
	return invoke('plugin:server-invites|server_invite_config_sharing', { serverId, paths })
}

export function setServerConfigSharing(
	serverId: string,
	path: string,
	shared: boolean,
): Promise<void> {
	return invoke('plugin:server-invites|server_invite_set_config_sharing', {
		serverId,
		path,
		shared,
	})
}
