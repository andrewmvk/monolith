import type { Archon } from '@modrinth/api-client'
import { formatLoaderLabel, type SelfHostedServerListing } from '@modrinth/ui'
import { useQueries, useQuery } from '@tanstack/vue-query'
import { computed } from 'vue'

import { canReadSshServerIcon, sshServerIconQueryOptions, sshServersQueryOptions } from './queries'
import { sshServerPath, useSshServerDetails } from './use-ssh-server-details'

/**
 * The saved SSH servers shaped for the Modrinth Hosting server list, with each server's
 * `server-icon.png` as its image once it has been read.
 */
export function useSelfHostedServers() {
	const { describeCapabilities } = useSshServerDetails()

	const serversQuery = useQuery(sshServersQueryOptions())
	const servers = computed(() => serversQuery.data.value ?? [])

	const iconQueries = useQueries({
		queries: computed(() =>
			servers.value.map((server) =>
				sshServerIconQueryOptions(server.id, canReadSshServerIcon(server)),
			),
		),
	})

	const listings = computed<SelfHostedServerListing[]>(() =>
		servers.value.map((server, index) => ({
			server_id: server.id,
			name: server.name,
			mc_version: server.game_version,
			loader: server.loader ? (formatLoaderLabel(server.loader) as Archon.Servers.v0.Loader) : null,
			selfHosted: {
				to: sshServerPath(server.id),
				address: server.join_address ?? undefined,
				image: iconQueries.value[index]?.data ?? undefined,
				capabilities: describeCapabilities(server) ?? undefined,
			},
		})),
	)

	return { servers: listings, loading: serversQuery.isPending }
}
