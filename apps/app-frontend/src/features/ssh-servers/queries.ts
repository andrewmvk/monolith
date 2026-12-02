import type { QueryClient } from '@tanstack/vue-query'

import {
	getCachedSshServerIcon,
	getSshServer,
	getSshServerIcon,
	listSshServers,
} from '@/platform/app-lib/ssh-servers/commands'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import { sshContentKeys } from './content/queries'

export const sshServerKeys = {
	all: ['ssh-servers'] as const,
	list: () => [...sshServerKeys.all, 'list'] as const,
	detail: (id: string) => [...sshServerKeys.all, 'detail', id] as const,
	icon: (id: string) => [...sshServerKeys.all, 'icon', id] as const,
	cachedIcon: (id: string) => [...sshServerKeys.all, 'cached-icon', id] as const,
}

export const sshServersQueryOptions = () => ({
	networkMode: 'always' as const,
	queryKey: sshServerKeys.list(),
	queryFn: listSshServers,
	staleTime: Infinity,
})

export const sshServerQueryOptions = (id: string) => ({
	networkMode: 'always' as const,
	queryKey: sshServerKeys.detail(id),
	queryFn: () => getSshServer(id),
	staleTime: Infinity,
})

/** An icon can only be read once the host key is pinned, and only over SFTP. */
export const canReadSshServerIcon = (server: SshServer) =>
	server.host_key_fingerprint !== null && server.capabilities?.sftp !== false

/**
 * The server's `server-icon.png`, read over SFTP. Servers that cannot be reached without asking the
 * user first are skipped, and a failed read is not retried: the default server icon is shown
 * instead. The icon is looked up again after ten minutes.
 */
export const sshServerIconQueryOptions = (id: string, enabled: boolean) => ({
	networkMode: 'always' as const,
	queryKey: sshServerKeys.icon(id),
	queryFn: () => getSshServerIcon(id),
	enabled,
	retry: false,
	staleTime: 10 * 60 * 1000,
})

/**
 * The icon a server had when it was last opened. It is read from the app's cache and never
 * connects to the server, so a list of servers can show it.
 */
export const sshServerCachedIconQueryOptions = (id: string) => ({
	networkMode: 'always' as const,
	queryKey: sshServerKeys.cachedIcon(id),
	queryFn: () => getCachedSshServerIcon(id),
	staleTime: Infinity,
})

/** Reads a server again, to show what its host offers after the app checked it. */
export function refreshSshServerCapabilities(queryClient: QueryClient, serverId: string) {
	return Promise.all([
		queryClient.invalidateQueries({ queryKey: sshServerKeys.list() }),
		queryClient.invalidateQueries({ queryKey: sshServerKeys.detail(serverId) }),
	])
}

/** Refreshes what depends on the loader and versions a server runs, and on what it holds. */
export function invalidateSshServerInstallation(queryClient: QueryClient, serverId: string) {
	return Promise.all([
		queryClient.invalidateQueries({ queryKey: sshServerKeys.list() }),
		queryClient.invalidateQueries({ queryKey: sshServerKeys.detail(serverId) }),
		queryClient.invalidateQueries({ queryKey: sshContentKeys.all(serverId) }),
	])
}
