import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'

import {
	exportSshPack,
	importSshPack,
	listSshPackExportCandidates,
} from '@/platform/app-lib/ssh-content/commands'
import type {
	SshPackExportRequest,
	SshPackImportReport,
} from '@/platform/app-lib/ssh-content/types'

import { useSshFailureNotifier } from '../error-messages'
import { useSshOperationTracker } from '../use-operation-progress'
import { sshContentKeys } from './queries'

const messages = defineMessages({
	exporting: {
		id: 'app.ssh-servers.pack.exporting',
		defaultMessage: 'Exporting {name}',
	},
	importing: {
		id: 'app.ssh-servers.pack.importing',
		defaultMessage: 'Importing {name}',
	},
	exportFailed: {
		id: 'app.ssh-servers.pack.export-failed',
		defaultMessage: 'Failed to export the modpack',
	},
	importComplete: {
		id: 'app.ssh-servers.pack.import-complete',
		defaultMessage: 'Import complete',
	},
	importCompleteText: {
		id: 'app.ssh-servers.pack.import-complete-text',
		defaultMessage:
			'{count, plural, one {# item was} other {# items were}} added to {server}.{skipped, plural, =0 {} one { # entry was left out because its path is not allowed.} other { # entries were left out because their paths are not allowed.}}',
	},
	importFailed: {
		id: 'app.ssh-servers.pack.import-failed',
		defaultMessage: 'Failed to import the modpack',
	},
})

/**
 * Exports the content of a self-hosted server as a modpack and imports one into it. Both run as
 * one operation that the download manager shows and can stop. Failures and the result of an import
 * are reported with notifications; the export modal reports a finished export itself.
 */
export function useSshPackTransfer() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const { runTracked } = useSshOperationTracker()
	const queryClient = useQueryClient()

	const notifyFailure = useSshFailureNotifier()

	/** Resolves to whether the modpack was written. */
	async function exportPack(server: { id: string; name: string }, request: SshPackExportRequest) {
		const name = request.name ?? server.name
		try {
			await runTracked(
				{ server, label: formatMessage(messages.exporting, { name }) },
				(operationId, onProgress) => exportSshPack(server.id, request, operationId, onProgress),
			)
			return true
		} catch (error) {
			notifyFailure(formatMessage(messages.exportFailed), error)
			return false
		}
	}

	async function importPack(
		server: { id: string; name: string },
		path: string,
		name: string,
		includeFiles: boolean,
	): Promise<SshPackImportReport | undefined> {
		try {
			const report = await runTracked(
				{ server, label: formatMessage(messages.importing, { name }) },
				(operationId, onProgress) =>
					importSshPack(server.id, { path, include_files: includeFiles }, operationId, onProgress),
			)
			addNotification({
				title: formatMessage(messages.importComplete),
				text: formatMessage(messages.importCompleteText, {
					count: report.content + report.files,
					server: server.name,
					skipped: report.skipped,
				}),
				type: 'success',
			})
			return report
		} catch (error) {
			notifyFailure(formatMessage(messages.importFailed), error)
			return undefined
		} finally {
			void queryClient.invalidateQueries({ queryKey: sshContentKeys.all(server.id) })
		}
	}

	return {
		exportPack,
		importPack,
		listExportCandidates: listSshPackExportCandidates,
	}
}
