import { invoke } from '@tauri-apps/api/core'

import { progressChannel } from '../progress-channel'
import type { SshTransferProgress } from '../ssh-files/types'
import type {
	SshBackup,
	SshBackupCandidate,
	SshBackupCreateReport,
	SshBackupCreateRequest,
	SshBackupRestoreReport,
	SshBackupRestoreRequest,
} from './types'

/** The backups of a server on this computer, newest first. */
export function listSshBackups(serverId: string): Promise<SshBackup[]> {
	return invoke('plugin:ssh-backups|ssh_backup_list', { serverId })
}

/** What the file picker of a backup shows inside a folder. `null` is the top. */
export function listSshBackupCandidates(
	serverId: string,
	parent: string | null,
): Promise<SshBackupCandidate[]> {
	return invoke('plugin:ssh-backups|ssh_backup_candidates', { serverId, parent })
}

/** Streams the files of a server over SFTP into a new zip on this computer. */
export function createSshBackup(
	serverId: string,
	request: SshBackupCreateRequest,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshBackupCreateReport> {
	return invoke('plugin:ssh-backups|ssh_backup_create', {
		serverId,
		request,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

export function renameSshBackup(serverId: string, backupId: string, name: string): Promise<void> {
	return invoke('plugin:ssh-backups|ssh_backup_rename', { serverId, backupId, name })
}

/** Deletes backups and their zips. Resolves to how many were removed. */
export function deleteSshBackups(serverId: string, backupIds: string[]): Promise<number> {
	return invoke('plugin:ssh-backups|ssh_backup_delete', { serverId, backupIds })
}

/** Streams the entries of a backup back to the server. */
export function restoreSshBackup(
	serverId: string,
	backupId: string,
	request: SshBackupRestoreRequest,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshBackupRestoreReport> {
	return invoke('plugin:ssh-backups|ssh_backup_restore', {
		serverId,
		backupId,
		request,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Copies the zip of a backup to a place on this computer. */
export function exportSshBackup(
	serverId: string,
	backupId: string,
	destination: string,
): Promise<void> {
	return invoke('plugin:ssh-backups|ssh_backup_export', { serverId, backupId, destination })
}
