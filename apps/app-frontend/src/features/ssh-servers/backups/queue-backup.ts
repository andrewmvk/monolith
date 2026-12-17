import type { Archon } from '@modrinth/api-client'

import type { SshBackup } from '@/platform/app-lib/ssh-backups/types'

/**
 * A backup in the shape the shared backup components take. They were made for the backups of
 * Modrinth Hosting, so what only those have is left empty: a zip on this computer is never
 * queued, automatic or created by someone else.
 */
export function toQueueBackup(backup: SshBackup): Archon.BackupsQueue.v1.BackupQueueBackup {
	return {
		id: backup.id,
		name: backup.name,
		created_at: backup.created,
		status: 'done',
		locked: false,
		automated: false,
		history: [],
	}
}
