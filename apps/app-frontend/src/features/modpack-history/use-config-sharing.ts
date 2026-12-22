import { useVIntl } from '@modrinth/ui'
import { useMutation, useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed } from 'vue'

import {
	serverConfigSharingQueryOptions,
	serverInviteKeys,
} from '@/features/server-invites/queries'
import type { ModpackOwner, ModpackRecord } from '@/platform/app-lib/modpack-history/types'
import { setServerConfigSharing } from '@/platform/app-lib/server-invites/commands'

import { customizationsMessages } from './customizations-messages'
import { useModpackHistoryFailureNotifier } from './error-messages'

/** Which of the changed files of a server go to its players, and the choice of the owner. */
export function useConfigSharing(owner: () => ModpackOwner, records: () => ModpackRecord[]) {
	const { formatMessage } = useVIntl()
	const queryClient = useQueryClient()
	const notifyFailure = useModpackHistoryFailureNotifier()

	const paths = computed(() => {
		const changed = records().filter(
			(record) => record.area !== 'content' && record.kind !== 'file_removed',
		)
		return [...new Set(changed.map((record) => record.path))].sort()
	})
	const query = useQuery(
		computed(() => ({
			...serverConfigSharingQueryOptions(owner().id, paths.value),
			enabled: owner().kind === 'ssh_server' && paths.value.length > 0,
		})),
	)

	const mutation = useMutation({
		scope: { id: 'server-config-sharing' },
		mutationFn: (change: { path: string; shared: boolean }) =>
			setServerConfigSharing(owner().id, change.path, change.shared),
		onMutate: async ({ path, shared }) => {
			const queryKey = serverInviteKeys.configSharing(owner().id)
			await queryClient.cancelQueries({ queryKey })
			queryClient.setQueriesData<Record<string, boolean>>({ queryKey }, (previous) =>
				previous && path in previous ? { ...previous, [path]: shared } : previous,
			)
		},
		onError: (error) => notifyFailure(formatMessage(customizationsMessages.sharingFailed), error),
		onSettled: () =>
			queryClient.invalidateQueries({ queryKey: serverInviteKeys.configSharing(owner().id) }),
	})

	return {
		sharing: computed(() => query.data.value),
		setShared: (path: string, shared: boolean) => mutation.mutate({ path, shared }),
	}
}
