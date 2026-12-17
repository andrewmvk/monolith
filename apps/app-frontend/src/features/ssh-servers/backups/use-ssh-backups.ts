import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, reactive, toValue } from 'vue'

import {
	createSshBackup,
	deleteSshBackups,
	exportSshBackup,
	renameSshBackup,
	restoreSshBackup,
} from '@/platform/app-lib/ssh-backups/commands'
import type { SshBackup, SshBackupCreateReport } from '@/platform/app-lib/ssh-backups/types'
import type { SshTransferProgress } from '@/platform/app-lib/ssh-files/types'
import { pickSavePath } from '@/platform/native-paths'

import { sshConsoleKeys } from '../console/queries'
import { sshContentKeys } from '../content/queries'
import { describeSshError, useSshFailureNotifier } from '../error-messages'
import { sshFileKeys } from '../files/queries'
import { sshServerQueryOptions } from '../queries'
import { sshPropertiesKeys } from '../settings-modal/queries'
import { useSshOperationTracker } from '../use-operation-progress'
import { sshBackupKeys } from './queries'

/** How many backups are being made or restored, by server. They outlive the page. */
const runningOperations = reactive(new Map<string, number>())

const messages = defineMessages({
	creating: {
		id: 'app.ssh-servers.backups.creating',
		defaultMessage: 'Creating backup {name}',
	},
	restoring: {
		id: 'app.ssh-servers.backups.restoring',
		defaultMessage: 'Restoring backup {name}',
	},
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

/**
 * Making, restoring, renaming, deleting and saving the zip backups of a self-hosted server. Making
 * and restoring are operations that the download manager shows and can stop. Failures and results
 * are reported with notifications.
 */
export function useSshBackups(serverId: MaybeRefOrGetter<string>) {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()
	const notifyFailure = useSshFailureNotifier()
	const { runTracked } = useSshOperationTracker()

	const isBusy = computed(() => (runningOperations.get(toValue(serverId)) ?? 0) > 0)

	function refreshBackups(id: string) {
		return queryClient.invalidateQueries({ queryKey: sshBackupKeys.all(id) })
	}

	async function run<T>(
		label: string,
		start: (operationId: string, onProgress: (progress: SshTransferProgress) => void) => Promise<T>,
	): Promise<T> {
		const id = toValue(serverId)
		const server = await queryClient.fetchQuery(sshServerQueryOptions(id))
		runningOperations.set(id, (runningOperations.get(id) ?? 0) + 1)
		try {
			return await runTracked({ server: { id, name: server.name }, label }, start)
		} finally {
			runningOperations.set(id, (runningOperations.get(id) ?? 1) - 1)
		}
	}

	/** Resolves to the report, or `undefined` when the backup was not made. */
	async function createBackup(
		name: string,
		options: { quiet?: boolean } = {},
	): Promise<SshBackupCreateReport | undefined> {
		const id = toValue(serverId)
		try {
			const report = await run(
				formatMessage(messages.creating, { name }),
				(operationId, onProgress) => createSshBackup(id, name, operationId, onProgress),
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
	 * Puts a backup back on the server. The server is backed up first, and nothing is restored when
	 * that fails. Resolves to whether the backup was restored.
	 */
	async function restoreBackup(
		backup: SshBackup,
		options: { deleteExtra: boolean },
	): Promise<boolean> {
		const id = toValue(serverId)
		const safety = await createBackup(
			formatMessage(messages.safetyBackupName, { name: backup.name }),
			{ quiet: true },
		)
		if (!safety) return false
		try {
			const report = await run(
				formatMessage(messages.restoring, { name: backup.name }),
				(operationId, onProgress) =>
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
		createBackup,
		restoreBackup,
		renameBackup,
		deleteBackups,
		saveBackup,
	}
}
