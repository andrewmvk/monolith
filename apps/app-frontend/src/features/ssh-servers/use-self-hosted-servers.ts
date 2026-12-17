import type { Archon } from '@modrinth/api-client'
import type { SelfHostedServerListing } from '@modrinth/ui'
import { useQueries, useQuery } from '@tanstack/vue-query'
import { computed } from 'vue'

import { sshServerCachedIconQueryOptions, sshServersQueryOptions } from './queries'
import { sshServerPath, useSshServerDetails } from './use-ssh-server-details'

/** The loaders the Hosting list can label, by the id a saved server stores. */
const listedLoaders: Record<string, Archon.Servers.v0.Loader> = {
	vanilla: 'Vanilla',
	fabric: 'Fabric',
	quilt: 'Quilt',
	forge: 'Forge',
	neoforge: 'NeoForge',
	paper: 'Paper',
	purpur: 'Purpur',
	spigot: 'Spigot',
}

/**
 * The saved SSH servers shaped for the Modrinth Hosting server list, with the `server-icon.png`
 * each one had when it was last opened. The icons come from the app's cache: listing the servers
 * never connects to them.
 */
export function useSelfHostedServers() {
	const { describeCapabilities } = useSshServerDetails()

	const serversQuery = useQuery(sshServersQueryOptions())
	const servers = computed(() => serversQuery.data.value ?? [])

	const iconQueries = useQueries({
		queries: computed(() =>
			servers.value.map((server) => sshServerCachedIconQueryOptions(server.id)),
		),
	})

	const listings = computed<SelfHostedServerListing[]>(() =>
		servers.value.map((server, index) => ({
			server_id: server.id,
			name: server.name,
			mc_version: server.game_version,
			loader: server.loader ? (listedLoaders[server.loader] ?? null) : null,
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
