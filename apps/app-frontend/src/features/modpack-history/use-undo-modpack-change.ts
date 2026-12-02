import { injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useMutation, useQueryClient } from '@tanstack/vue-query'

import { useSshOperationTracker } from '@/features/ssh-servers/use-operation-progress'
import { undoModpackChange } from '@/platform/app-lib/modpack-history/commands'
import type { ModpackOwner, UndoResult } from '@/platform/app-lib/modpack-history/types'

import { useModpackHistoryFailureNotifier } from './error-messages'
import { invalidateModpackOwner, modpackHistoryKeys } from './queries'
import { undoDoneMessages, undoFailedMessages, undoMessages } from './undo-messages'

export function useUndoModpackChange(owner: () => ModpackOwner, ownerName: () => string) {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()
	const { runTracked } = useSshOperationTracker()
	const notifyFailure = useModpackHistoryFailureNotifier()

	function run(recordId: string): Promise<UndoResult> {
		const target = owner()
		if (target.kind === 'ssh_server') {
			return runTracked(
				{
					server: { id: target.id, name: ownerName() },
					label: formatMessage(undoMessages.running, { name: ownerName() }),
				},
				(operationId, onProgress) => undoModpackChange(target, recordId, operationId, onProgress),
			)
		}
		return undoModpackChange(target, recordId, crypto.randomUUID(), () => undefined)
	}

	return useMutation({
		mutationFn: run,
		onSuccess: (result) => {
			queryClient.setQueryData(modpackHistoryKeys.reconciled(owner()), result.history)
			const { effect } = result
			if (effect.result === 'done') {
				addNotification({
					type: 'success',
					title: formatMessage(undoMessages.doneTitle),
					text: formatMessage(undoDoneMessages[effect.action], { label: effect.label }),
				})
				return
			}
			addNotification({
				type: 'warning',
				title: formatMessage(undoMessages.failedTitle),
				text: formatMessage(undoFailedMessages[effect.reason], { label: effect.label }),
			})
		},
		onError: (error) => notifyFailure(formatMessage(undoMessages.errorTitle), error),
		onSettled: () => invalidateModpackOwner(queryClient, owner()),
	})
}
