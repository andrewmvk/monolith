import {
	type BackupAdmonitionEntry,
	defineMessages,
	injectNotificationManager,
	useVIntl,
} from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, reactive, toValue } from 'vue'

import {
	createSshBackup,
	deleteSshBackups,
	exportSshBackup,
	renameSshBackup,
	restoreSshBackup,
} from '@/platform/app-lib/ssh-backups/commands'
import type {
	SshBackup,
	SshBackupCreateReport,
	SshBackupSelection,
} from '@/platform/app-lib/ssh-backups/types'
import { cancelSshOperation } from '@/platform/app-lib/ssh-files/commands'
import type { SshTransferProgress } from '@/platform/app-lib/ssh-files/types'
import { pickSavePath } from '@/platform/native-paths'

import { sshConsoleKeys } from '../console/queries'
import { sshContentKeys } from '../content/queries'
import { describeSshError, useSshFailureNotifier } from '../error-messages'
import { sshFileKeys } from '../files/queries'
import { sshPropertiesKeys } from '../settings-modal/queries'
import { sshBackupKeys } from './queries'

type OperationType = 'create' | 'restore'

interface BackupOperation {
	id: string
	serverId: string
	type: OperationType
	/** The name of the backup being made, or restored. */
	name: string
	progress: number
	startedAt: string
	cancelling: boolean
}

/**
 * The backups that are being made or restored. They outlive the page, so leaving the Backups tab
 * and coming back shows the same progress.
 */
const operations = reactive(new Map<string, BackupOperation>())

const messages = defineMessages({
	createdTitle: { id: 'app.ssh-servers.backups.created-title', defaultMessage: 'Backup created' },
	createdText: {
		id: 'app.ssh-servers.backups.created-text',
		defaultMessage:
			'{name} was saved on this computer.{skipped, plural, =0 {} one { # file could not be read and was left out.} other { # files could not be read and were left out.}}{changed, plural, =0 {} one { # file changed while it was copied.} other { # files changed while they were copied.}}',
	},
	createFailed: {
		id: 'app.ssh-servers.backups.create-failed',
		defaultMessage: 'Failed to create the backup',
	},
	restoredTitle: {
		id: 'app.ssh-servers.backups.restored-title',
		defaultMessage: 'Backup restored',
	},
	restoredText: {
		id: 'app.ssh-servers.backups.restored-text',
		defaultMessage:
			'{name} was put back on the server.{deleted, plural, =0 {} one { # item that is not in the backup was removed.} other { # items that are not in the backup were removed.}}',
	},
	restoreFailed: {
		id: 'app.ssh-servers.backups.restore-failed',
		defaultMessage: 'Failed to restore the backup',
	},
	safetyBackupName: {
		id: 'app.ssh-servers.backups.safety-backup-name',
		defaultMessage: 'Before restoring "{name}"',
	},
	deleteFailed: {
		id: 'app.ssh-servers.backups.delete-failed',
		defaultMessage: 'Failed to delete {count, plural, one {the backup} other {# backups}}',
	},
	exportedTitle: {
		id: 'app.ssh-servers.backups.exported-title',
		defaultMessage: 'Backup saved',
	},
	exportedText: {
		id: 'app.ssh-servers.backups.exported-text',
		defaultMessage: '{name} was saved to {path}.',
	},
	exportFailed: {
		id: 'app.ssh-servers.backups.export-failed',
		defaultMessage: 'Failed to save the backup',
	},
})

function progressOf(progress: SshTransferProgress) {
	return progress.bytes_total > 0 ? Math.min(progress.bytes_done / progress.bytes_total, 1) : 0
}

/**
 * Making, restoring, renaming, deleting and saving the zip backups of a self-hosted server. Making
 * and restoring are operations that report how far they are and can be stopped, the way the Files
 * tab handles transfers. Failures and results are reported with notifications.
 */
export function useSshBackups(serverId: MaybeRefOrGetter<string>) {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()
	const notifyFailure = useSshFailureNotifier()

	const active = computed(() =>
		[...operations.values()].filter((operation) => operation.serverId === toValue(serverId)),
	)
	const isBusy = computed(() => active.value.length > 0)

	/** The running operations in the shape the backup progress banner takes. */
	const entries = computed<BackupAdmonitionEntry[]>(() =>
		active.value.map(
			(operation): BackupAdmonitionEntry => ({
				key: operation.id,
				backupId: operation.id,
				type: operation.type,
				state: 'ongoing',
				progress: operation.progress,
				operationId: null,
				syntheticLegacy: false,
				name: operation.name,
				timestamp: operation.startedAt,
			}),
		),
	)

	const cancelling = computed(() => active.value.some((operation) => operation.cancelling))

	async function cancel(id: string) {
		const running = operations.get(id)
		if (!running || running.cancelling) return
		running.cancelling = true
		await cancelSshOperation(id).catch(() => undefined)
	}

	function refreshBackups(id: string) {
		return queryClient.invalidateQueries({ queryKey: sshBackupKeys.all(id) })
	}

	async function run<T>(
		type: OperationType,
		name: string,
		start: (operationId: string, onProgress: (progress: SshTransferProgress) => void) => Promise<T>,
	): Promise<T> {
		const id = crypto.randomUUID()
		operations.set(id, {
			id,
			serverId: toValue(serverId),
			type,
			name,
			progress: 0,
			startedAt: new Date().toISOString(),
			cancelling: false,
		})
		try {
			return await start(id, (progress) => {
				const running = operations.get(id)
				if (running) running.progress = progressOf(progress)
			})
		} finally {
			operations.delete(id)
		}
	}

	/** Resolves to the report, or `undefined` when the backup was not made. */
	async function createBackup(
		name: string,
		selection: SshBackupSelection,
		options: { quiet?: boolean } = {},
	): Promise<SshBackupCreateReport | undefined> {
		const id = toValue(serverId)
		try {
			const report = await run('create', name, (operationId, onProgress) =>
				createSshBackup(id, { name, selection }, operationId, onProgress),
			)
			if (!options.quiet) {
				addNotification({
					title: formatMessage(messages.createdTitle),
					text: formatMessage(messages.createdText, {
						name: report.backup.name,
						skipped: report.skipped.length,
						changed: report.changed.length,
					}),
					type: report.skipped.length > 0 ? 'warning' : 'success',
				})
			}
			return report
		} catch (error) {
			notifyFailure(formatMessage(messages.createFailed), error)
			return undefined
		} finally {
			void refreshBackups(id)
		}
	}

	/**
	 * Puts a backup back on the server. With `safetyBackup`, the part of the server the restore
	 * replaces is backed up first, and nothing is restored when that fails. Resolves to whether
	 * the backup was restored.
	 */
	async function restoreBackup(
		backup: SshBackup,
		options: { deleteExtra: boolean; safetyBackup: boolean },
	): Promise<boolean> {
		const id = toValue(serverId)
		if (options.safetyBackup) {
			const safety = await createBackup(
				formatMessage(messages.safetyBackupName, { name: backup.name }),
				backup.selection,
				{ quiet: true },
			)
			if (!safety) return false
		}
		try {
			const report = await run('restore', backup.name, (operationId, onProgress) =>
				restoreSshBackup(
					id,
					backup.id,
					{ delete_extra: options.deleteExtra },
					operationId,
					onProgress,
				),
			)
			addNotification({
				title: formatMessage(messages.restoredTitle),
				text: formatMessage(messages.restoredText, {
					name: backup.name,
					deleted: report.deleted,
				}),
				type: 'success',
			})
			return true
		} catch (error) {
			notifyFailure(formatMessage(messages.restoreFailed), error)
			return false
		} finally {
			void queryClient.invalidateQueries({ queryKey: sshFileKeys.all(id) })
			void queryClient.invalidateQueries({ queryKey: sshContentKeys.all(id) })
			void queryClient.invalidateQueries({ queryKey: sshConsoleKeys.all(id) })
			void queryClient.invalidateQueries({ queryKey: sshPropertiesKeys.all(id) })
			void refreshBackups(id)
		}
	}

	/** Fails with a readable message, which the rename dialog shows itself. */
	async function renameBackup(backupId: string, name: string) {
		const id = toValue(serverId)
		try {
			await renameSshBackup(id, backupId, name)
		} catch (error) {
			throw new Error(describeSshError(error, formatMessage))
		} finally {
			void refreshBackups(id)
		}
	}

	/** Resolves to whether the backups were deleted. */
	async function deleteBackups(backupIds: string[]): Promise<boolean> {
		const id = toValue(serverId)
		try {
			await deleteSshBackups(id, backupIds)
			return true
		} catch (error) {
			notifyFailure(formatMessage(messages.deleteFailed, { count: backupIds.length }), error)
			return false
		} finally {
			void refreshBackups(id)
		}
	}

	/** Asks where to save the zip of a backup and copies it there. */
	async function saveBackup(backup: SshBackup) {
		const destination = await pickSavePath(`${backup.name}.zip`)
		if (!destination) return
		try {
			await exportSshBackup(toValue(serverId), backup.id, destination)
			addNotification({
				title: formatMessage(messages.exportedTitle),
				text: formatMessage(messages.exportedText, { name: backup.name, path: destination }),
				type: 'success',
			})
		} catch (error) {
			notifyFailure(formatMessage(messages.exportFailed), error)
		}
	}

	return {
		isBusy,
		cancelling,
		entries,
		cancel,
		createBackup,
		restoreBackup,
		renameBackup,
		deleteBackups,
		saveBackup,
	}
}
