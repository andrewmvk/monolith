import type { Query } from '@tanstack/vue-query'

import {
	getSshConsoleCapabilities,
	getSshServerMetrics,
	getSshServerStatus,
} from '@/platform/app-lib/ssh-console/commands'
import type { SshServerMetrics } from '@/platform/app-lib/ssh-console/types'
import { getSshProcessStatus } from '@/platform/app-lib/ssh-process/commands'

export const sshConsoleKeys = {
	all: (serverId: string) => ['ssh-server-console', serverId] as const,
	capabilities: (serverId: string) => [...sshConsoleKeys.all(serverId), 'capabilities'] as const,
	status: (serverId: string) => [...sshConsoleKeys.all(serverId), 'status'] as const,
	metrics: (serverId: string) => [...sshConsoleKeys.all(serverId), 'metrics'] as const,
	process: (serverId: string) => [...sshConsoleKeys.all(serverId), 'process'] as const,
}

/**
 * What the console can do, read from the server's properties and log. A failure is not retried:
 * the page shows the connection problem instead. It is not read again when the window regains
 * focus: the log tail already notices a lost connection, and a refetch would only make an
 * unreachable server look like it is coming back.
 */
export const sshConsoleCapabilitiesQueryOptions = (serverId: string, enabled: boolean) => ({
	networkMode: 'always' as const,
	queryKey: sshConsoleKeys.capabilities(serverId),
	queryFn: () => getSshConsoleCapabilities(serverId),
	enabled,
	staleTime: 30_000,
	refetchOnWindowFocus: false,
	retry: false,
})

/**
 * Whether the server answers a status ping. It polls every few seconds while a page that shows it
 * is open, and the ping runs on this computer's network, so it works while the system reports
 * being offline.
 */
export const sshServerStatusQueryOptions = (
	serverId: string,
	serverPort: number | null,
	enabled: boolean,
) => ({
	networkMode: 'always' as const,
	queryKey: sshConsoleKeys.status(serverId),
	queryFn: () => getSshServerStatus(serverId, serverPort),
	enabled,
	refetchInterval: 5_000,
	staleTime: 0,
	retry: false,
})

const METRICS_INTERVAL_MS = 3_000

/**
 * The load of the server, read from its host. It polls only while something that shows it is
 * mounted, and stops once the host turns out not to offer it, since that does not change while
 * the session lasts. A failed read is not retried: the next poll is the retry.
 */
export const sshServerMetricsQueryOptions = (serverId: string, enabled: boolean) => ({
	networkMode: 'always' as const,
	queryKey: sshConsoleKeys.metrics(serverId),
	queryFn: () => getSshServerMetrics(serverId),
	enabled,
	refetchInterval: (query: Query<SshServerMetrics>) =>
		query.state.data?.available === false ? false : METRICS_INTERVAL_MS,
	staleTime: 0,
	refetchOnWindowFocus: false,
	retry: false,
})

/**
 * Whether the server's process runs, found on its host over SSH. It needs Shell mode. A booting
 * server that does not answer pings yet still has a process, so this tells starting from offline.
 */
export const sshProcessStatusQueryOptions = (serverId: string, enabled: boolean) => ({
	networkMode: 'always' as const,
	queryKey: sshConsoleKeys.process(serverId),
	queryFn: () => getSshProcessStatus(serverId),
	enabled,
	refetchInterval: 4_000,
	staleTime: 0,
	refetchOnWindowFocus: false,
	retry: false,
})
