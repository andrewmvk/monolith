import { defineMessages, useVIntl } from '@modrinth/ui'

import { exportSshPack, listSshPackExportCandidates } from '@/platform/app-lib/ssh-content/commands'
import type { SshPackExportRequest } from '@/platform/app-lib/ssh-content/types'

import { useSshFailureNotifier } from '../error-messages'
import { useSshOperationTracker } from '../use-operation-progress'

const messages = defineMessages({
	exporting: {
		id: 'app.ssh-servers.pack.exporting',
		defaultMessage: 'Exporting {name}',
	},
	exportFailed: {
		id: 'app.ssh-servers.pack.export-failed',
		defaultMessage: 'Failed to export the modpack',
	},
})

/**
 * Exports the content of a self-hosted server as a modpack. It runs as one operation that the
 * download manager shows and can stop. A failure is reported with a notification; the export modal
 * reports a finished export itself.
 */
export function useSshPackTransfer() {
	const { formatMessage } = useVIntl()
	const { runTracked } = useSshOperationTracker()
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

	return {
		exportPack,
		listExportCandidates: listSshPackExportCandidates,
	}
}
