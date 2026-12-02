import { useQuery } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, toValue } from 'vue'

import { canReadSshServerIcon, sshServerIconQueryOptions, sshServerQueryOptions } from './queries'

/** The icon of a self-hosted server, which is undefined until it is read or when it has none. */
export function useSshServerIcon(serverId: MaybeRefOrGetter<string | null>) {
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
	return computed(() => iconQuery.data.value ?? undefined)
}
