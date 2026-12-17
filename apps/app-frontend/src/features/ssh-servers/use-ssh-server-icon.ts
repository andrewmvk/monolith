import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, toValue, watch } from 'vue'

import {
	canReadSshServerIcon,
	sshServerIconQueryOptions,
	sshServerKeys,
	sshServerQueryOptions,
} from './queries'

/**
 * The icon of a self-hosted server, which is undefined until it is read or when it has none.
 * Reading it connects to the server, and what is read is what the server list shows afterwards.
 */
export function useSshServerIcon(serverId: MaybeRefOrGetter<string | null>) {
	const queryClient = useQueryClient()
	const id = computed(() => toValue(serverId))
	const serverQuery = useQuery(
		computed(() => ({
			...sshServerQueryOptions(id.value ?? ''),
			enabled: id.value !== null,
		})),
	)
	const iconQuery = useQuery(
		computed(() => {
			const server = serverQuery.data.value
			return sshServerIconQueryOptions(
				id.value ?? '',
				id.value !== null && !!server && canReadSshServerIcon(server),
			)
		}),
	)
	watch(iconQuery.data, (icon) => {
		if (id.value !== null && icon !== undefined) {
			queryClient.setQueryData(sshServerKeys.cachedIcon(id.value), icon)
		}
	})
	return computed(() => iconQuery.data.value ?? undefined)
}
