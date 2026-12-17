import { useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { computed, ref } from 'vue'

import { trackServerOperation } from '@/components/ui/download-manager/server-operations'
import { cancelSshOperation } from '@/platform/app-lib/ssh-files/commands'
import type { SshTransferProgress } from '@/platform/app-lib/ssh-files/types'

import { describeSshError, sshErrorCode } from './error-messages'
import { sshServerKeys } from './queries'

const runningOperations = ref<Record<string, number>>({})

function countOperation(serverId: string, change: 1 | -1) {
	runningOperations.value = {
		...runningOperations.value,
		[serverId]: (runningOperations.value[serverId] ?? 0) + change,
	}
}

/** Whether a tracked operation is running on the server, wherever it was started. */
export function useSshServerBusy(serverId: () => string) {
	return computed(() => (runningOperations.value[serverId()] ?? 0) > 0)
}

interface SshTrackedOperation {
	server: { id: string; name: string }
	/** What is being done, such as "Uploading 3 files". */
	label: string
}

/**
 * Runs a long operation on a server and shows it in the download manager, which shows how far it
 * is and can stop it. The operation is registered under the id that `run` is given, which the
 * command that does the work is given too. Errors are rethrown for the caller to report with a
 * notification.
 */
export function useSshOperationTracker() {
	const { formatMessage } = useVIntl()
	const queryClient = useQueryClient()

	async function runTracked<T>(
		operation: SshTrackedOperation,
		run: (operationId: string, onProgress: (progress: SshTransferProgress) => void) => Promise<T>,
	): Promise<T> {
		const operationId = crypto.randomUUID()
		const task = trackServerOperation({
			id: operationId,
			serverName: operation.server.name,
			iconUrl: queryClient.getQueryData<string | null>(sshServerKeys.icon(operation.server.id)),
			label: operation.label,
			onCancel: () => cancelSshOperation(operationId).catch(() => undefined),
		})
		countOperation(operation.server.id, 1)
		try {
			const result = await run(operationId, task.update)
			task.succeed()
			return result
		} catch (error) {
			const code = sshErrorCode(error)
			if (code === 'ssh_cancelled') task.canceled()
			else if (code === 'invite_config_review_required') task.discard()
			else task.fail(describeSshError(error, formatMessage))
			throw error
		} finally {
			countOperation(operation.server.id, -1)
		}
	}

	return { runTracked }
}
