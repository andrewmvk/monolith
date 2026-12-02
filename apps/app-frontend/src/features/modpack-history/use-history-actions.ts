import { useVIntl } from '@modrinth/ui'
import { useMutation, useQueryClient } from '@tanstack/vue-query'

import { setModpackUpdateMode } from '@/platform/app-lib/modpack-history/commands'
import type {
	ModpackOwner,
	ModpackOwnerHistory,
	ModpackUpdateMode,
} from '@/platform/app-lib/modpack-history/types'

import { customizationsMessages } from './customizations-messages'
import { useModpackHistoryFailureNotifier } from './error-messages'
import { modpackHistoryKeys } from './queries'

export function useHistoryActions(owner: () => ModpackOwner) {
	const { formatMessage } = useVIntl()
	const queryClient = useQueryClient()
	const notifyFailure = useModpackHistoryFailureNotifier()

	const updateMode = useMutation({
		mutationFn: (mode: ModpackUpdateMode) => setModpackUpdateMode(owner(), mode),
		onMutate: async (mode) => {
			const key = modpackHistoryKeys.reconciled(owner())
			await queryClient.cancelQueries({ queryKey: key })
			const previous = queryClient.getQueryData<ModpackOwnerHistory>(key)
			if (previous?.current) {
				queryClient.setQueryData<ModpackOwnerHistory>(key, {
					...previous,
					current: {
						...previous.current,
						summary: { ...previous.current.summary, update_mode: mode },
					},
				})
			}
			return { previous }
		},
		onError: (error, _mode, context) => {
			if (context?.previous) {
				queryClient.setQueryData(modpackHistoryKeys.reconciled(owner()), context.previous)
			}
			notifyFailure(formatMessage(customizationsMessages.modeFailed), error)
		},
		onSettled: () =>
			queryClient.invalidateQueries({ queryKey: modpackHistoryKeys.stored(owner()) }),
	})

	return {
		setAutomatic: (value: boolean) => updateMode.mutate(value ? 'automatic' : 'manual'),
	}
}
