import type { QueryClient } from '@tanstack/vue-query'

import { listSshContent } from '@/platform/app-lib/ssh-content/commands'

export const sshContentKeys = {
	all: (serverId: string) => ['ssh-server-content', serverId] as const,
	list: (serverId: string) => [...sshContentKeys.all(serverId), 'list'] as const,
}

const refreshRequests = new Set<string>()

/** Makes the next load of a server's content ask CurseForge about every file again. */
export function requestContentRefresh(serverId: string) {
	refreshRequests.add(serverId)
}

/**
 * The content of a server. When nothing is cached yet, what the server has and what is already
 * known about it comes first, so the tab has something to show while new and changed files are
 * hashed, identified on Modrinth and checked for updates, which can take a while the first time.
 * Loading again after a change only runs the full listing, and opening the tab again does not load
 * anything: only a change, a failure to retry or the refresh button does. The SFTP session is the app's own
 * connection to a server the user runs, which may be on the local network, so this runs while the
 * system reports being offline. A failure is not retried: the connection problem state offers an
 * explicit retry instead.
 */
export const sshContentQueryOptions = (queryClient: QueryClient, serverId: string) => ({
	networkMode: 'always' as const,
	queryKey: sshContentKeys.list(serverId),
	queryFn: async () => {
		if (!queryClient.getQueryData(sshContentKeys.list(serverId))) {
			const known = await listSshContent(serverId, 'local', crypto.randomUUID(), () => undefined)
			queryClient.setQueryData(sshContentKeys.list(serverId), known)
		}
		const mode = refreshRequests.delete(serverId) ? 'refresh' : 'full'
		return await listSshContent(serverId, mode, crypto.randomUUID(), () => undefined)
	},
	staleTime: Infinity,
	refetchOnWindowFocus: false,
	retry: false,
})
