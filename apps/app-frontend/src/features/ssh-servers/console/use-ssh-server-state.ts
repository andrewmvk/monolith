import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, watch } from 'vue'

import { injectSshServerPage } from '../pages/context'
import {
	sshConsoleCapabilitiesQueryOptions,
	sshConsoleKeys,
	sshServerMetricsQueryOptions,
	sshServerStatusQueryOptions,
} from './queries'

/**
 * What is known about the running server: whether it answers a ping, and whether commands can be
 * sent to it. Every user of this shares the same queries, so only one of them, the one that is
 * always mounted with the server page, asks to react to changes of the server.
 */
export function useSshServerState(options: { syncChanges?: boolean } = {}) {
	const { server } = injectSshServerPage()
	const queryClient = useQueryClient()

	const serverId = computed(() => server.value?.id ?? '')

	const capabilitiesQuery = useQuery(
		computed(() => sshConsoleCapabilitiesQueryOptions(serverId.value, server.value !== undefined)),
	)
	const statusQuery = useQuery(
		computed(() =>
			sshServerStatusQueryOptions(
				serverId.value,
				capabilitiesQuery.data.value?.server_port ?? null,
				server.value !== undefined,
			),
		),
	)
	const metricsQuery = useQuery(
		computed(() => sshServerMetricsQueryOptions(serverId.value, server.value !== undefined)),
	)
	if (options.syncChanges) {
		watch(
			() => capabilitiesQuery.data.value?.server_port,
			(port, previous) => {
				if (port !== undefined && previous !== port) void statusQuery.refetch()
			},
		)

		watch(
			() => server.value?.modified,
			() => {
				if (serverId.value) {
					void queryClient.invalidateQueries({ queryKey: sshConsoleKeys.all(serverId.value) })
				}
			},
		)
	}

	const status = computed(() => statusQuery.data.value)
	/** Only known once the first ping has answered. */
	const isOnline = computed(() => status.value?.online === true)
	/**
	 * A process of the server runs on the host, which is true while it starts, or when it does not
	 * answer pings, as well as when it is online.
	 */
	const isRunning = computed(() => isOnline.value || metricsQuery.data.value?.running === true)
	const rconConfigured = computed(() => capabilitiesQuery.data.value?.rcon_configured === true)

	return {
		capabilitiesQuery,
		statusQuery,
		status,
		isOnline,
		isRunning,
		rconConfigured,
		/** Commands are possible unless the ping says the server is not running. */
		canSendCommands: computed(() => rconConfigured.value && status.value?.online !== false),
		/** The server can be stopped: it is running and has RCON. */
		canStop: computed(() => rconConfigured.value && isOnline.value),
		refreshCapabilities: () =>
			queryClient.invalidateQueries({ queryKey: sshConsoleKeys.capabilities(serverId.value) }),
	}
}
