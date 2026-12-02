import type { QueryClient } from '@tanstack/vue-query'

import { listSshContent } from '@/platform/app-lib/ssh-content/commands'

export const sshContentKeys = {
	all: (serverId: string) => ['ssh-server-content', serverId] as const,
	list: (serverId: string) => [...sshContentKeys.all(serverId), 'list'] as const,
}

/**
 * The content of a server. What the server has and what is already known about it comes first, so
 * the tab has something to show while new and changed files are hashed, identified on Modrinth and
 * checked for updates, which can take a while the first time. The SFTP session is the app's own
 * connection to a server the user runs, which may be on the local network, so this runs while the
 * system reports being offline. A failure is not retried: the connection problem state offers an
 * explicit retry instead.
 */
export const sshContentQueryOptions = (queryClient: QueryClient, serverId: string) => ({
	networkMode: 'always' as const,
	queryKey: sshContentKeys.list(serverId),
	queryFn: async () => {
		const known = await listSshContent(serverId, 'local', crypto.randomUUID(), () => undefined)
		queryClient.setQueryData(sshContentKeys.list(serverId), known)
		return await listSshContent(serverId, 'full', crypto.randomUUID(), () => undefined)
	},
	staleTime: 30_000,
	retry: false,
})
