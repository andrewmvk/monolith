import type { SshPackExportCandidate } from '../ssh-content/types'

/** The tree entry a backup's file picker shows, the same shape as the modpack export tree. */
export type SshBackupCandidate = SshPackExportCandidate

/** The part of a server a backup covers. */
export type SshBackupSelection =
	| { scope: 'server' }
	| { scope: 'world' }
	| { scope: 'custom'; included: string[]; excluded: string[] }

export type SshBackupScope = SshBackupSelection['scope']

export interface SshBackup {
	id: string
	name: string
	/** When the backup was made, as an RFC 3339 timestamp. */
	created: string
	/** The size of the zip on this computer. */
	size: number
	selection: SshBackupSelection
}

export interface SshBackupCreateRequest {
	name: string
	selection: SshBackupSelection
}

export interface SshSkippedFile {
	path: string
	reason: string
}

export interface SshBackupCreateReport {
	backup: SshBackup
	/** Files that could not be read and were left out. */
	skipped: SshSkippedFile[]
	/** Files whose size changed while they were read. */
	changed: string[]
}

export interface SshBackupRestoreRequest {
	/** Also remove the files of the backup's part of the server that are not in the backup. */
	delete_extra: boolean
}

export interface SshBackupRestoreReport {
	files: number
	bytes: number
	/** Files and folders removed because the backup does not have them. */
	deleted: number
}
