import type { ContentItem } from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, toValue } from 'vue'

import { getServerInviteServerSidePaths } from '@/platform/app-lib/server-invites/commands'

import { serverInviteKeys, serverInviteLinkQueryOptions } from './queries'

function withoutDisabledSuffix(path: string) {
	return path.replace(/\.disabled$/, '')
}

export function useInviteLockedContent(instanceId: MaybeRefOrGetter<string>) {
	const pathsQuery = useQuery(
		computed(() => ({
			networkMode: 'always' as const,
			queryKey: [...serverInviteKeys.all, 'server-side-paths', toValue(instanceId)] as const,
			queryFn: () => getServerInviteServerSidePaths(toValue(instanceId)),
			enabled: !!toValue(instanceId),
			staleTime: 60_000,
		})),
	)
	const lockedPaths = computed(() => new Set(pathsQuery.data.value ?? []))
	const linkQuery = useQuery(
		computed(() => ({
			...serverInviteLinkQueryOptions(toValue(instanceId)),
			enabled: !!toValue(instanceId),
		})),
	)
	/** Whether the instance was made from a server invite. */
	const isInvite = computed(() => !!linkQuery.data.value)

	function isLocked(item: ContentItem) {
		return !!item.file_path && lockedPaths.value.has(withoutDisabledSuffix(item.file_path))
	}

	return { isLocked, isInvite }
}
