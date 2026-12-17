import type { Labrinth, LauncherMeta } from '@modrinth/api-client'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type Ref } from 'vue'

import { injectModrinthClient } from '#ui/providers/api-client'
import { injectTags } from '#ui/providers/tags'

import type { GameVersionOption, LoaderVersionEntry } from '../types'

const MOD_LOADERS = ['fabric', 'forge', 'quilt', 'neoforge']
const LOADER_GAME_VERSION_PLACEHOLDER = '${modrinth.gameVersion}'
const MINECRAFT_SERVER_DOWNLOADS_START = Date.parse('2012-04-04T00:00:00Z')
const STALE_MS = 5 * 60 * 1000

type Manifest = LauncherMeta.Manifest.v0.Manifest

export interface ServerPlatformCatalogOptions {
	platform: Ref<string>
	gameVersion: Ref<string>
	/** Reads the loader manifest. `key` separates the cache of different sources. */
	manifestSource: {
		key: string
		fetch: (apiLoader: string, formatVersion: number) => Promise<Manifest>
	}
	/** Lists the newest stable loader versions first, so the first entry is the one to default to. */
	stableFirst?: boolean
}

function toApiLoaderName(loader: string) {
	return loader === 'neoforge' ? 'neo' : loader
}

function supportsMinecraftServer(version: Labrinth.Tags.v2.GameVersion) {
	return Date.parse(version.date) >= MINECRAFT_SERVER_DOWNLOADS_START
}

function manifestLoaderVersions(
	manifest: Manifest | undefined,
	gameVersion: string,
): LoaderVersionEntry[] {
	const entry = manifest?.gameVersions.find((item) => item.id === gameVersion)
	if (!manifest || !entry) return []
	if (entry.versionGroup) {
		return manifest.versionGroups?.find((group) => group.id === entry.versionGroup)?.loaders ?? []
	}
	const placeholder = manifest.gameVersions.find(
		(item) => item.id === LOADER_GAME_VERSION_PLACEHOLDER,
	)
	return placeholder ? placeholder.loaders : entry.loaders
}

function manifestGameVersions(manifest: Manifest | undefined): Set<string> | null {
	if (!manifest) return null
	const hasPlaceholder = manifest.gameVersions.some(
		(entry) => entry.id === LOADER_GAME_VERSION_PLACEHOLDER,
	)
	return new Set(
		manifest.gameVersions
			.filter((entry) => entry.id !== LOADER_GAME_VERSION_PLACEHOLDER)
			.filter((entry) => hasPlaceholder || entry.loaders.length > 0 || !!entry.versionGroup)
			.map((entry) => entry.id),
	)
}

function stableFirst(entries: LoaderVersionEntry[]) {
	return [...entries.filter((entry) => entry.stable), ...entries.filter((entry) => !entry.stable)]
}

/**
 * The Minecraft and loader versions a server can be set up with, for the installation settings
 * resolvers. Mod loaders read their manifest, Paper and Purpur ask their own download APIs, and
 * every other platform takes each Minecraft version that has a server download.
 */
export function useServerPlatformCatalog(options: ServerPlatformCatalogOptions) {
	const { platform, gameVersion, manifestSource } = options
	const client = injectModrinthClient()
	const tags = injectTags()
	const queryClient = useQueryClient()

	const apiLoader = computed(() =>
		MOD_LOADERS.includes(platform.value) ? toApiLoaderName(platform.value) : null,
	)
	const manifestFormatVersion = computed(() => (apiLoader.value === 'quilt' ? 1 : 0))

	const manifestQuery = useQuery({
		queryKey: computed(
			() =>
				[
					'loader-manifest',
					manifestSource.key,
					apiLoader.value,
					manifestFormatVersion.value,
				] as const,
		),
		queryFn: () => manifestSource.fetch(apiLoader.value!, manifestFormatVersion.value),
		enabled: computed(() => !!apiLoader.value),
		staleTime: STALE_MS,
	})

	const paperBuildsQuery = useQuery({
		queryKey: computed(() => ['paper-builds', gameVersion.value] as const),
		queryFn: () => client.paper.versions_v3.getBuilds(gameVersion.value),
		enabled: computed(() => platform.value === 'paper' && !!gameVersion.value),
		staleTime: STALE_MS,
	})

	const purpurBuildsQuery = useQuery({
		queryKey: computed(() => ['purpur-builds', gameVersion.value] as const),
		queryFn: () => client.purpur.versions_v2.getBuilds(gameVersion.value),
		enabled: computed(() => platform.value === 'purpur' && !!gameVersion.value),
		staleTime: STALE_MS,
	})

	const paperSupportedVersionsQuery = useQuery({
		queryKey: ['paper-supported-versions'] as const,
		queryFn: async () =>
			new Set(Object.values((await client.paper.versions_v3.getProject()).versions).flat()),
		enabled: computed(() => platform.value === 'paper'),
		staleTime: STALE_MS,
	})

	const purpurSupportedVersionsQuery = useQuery({
		queryKey: ['purpur-supported-versions'] as const,
		queryFn: async () => new Set((await client.purpur.versions_v2.getProject()).versions),
		enabled: computed(() => platform.value === 'purpur'),
		staleTime: STALE_MS,
	})

	const serverVersions = computed(() => tags.gameVersions.value.filter(supportsMinecraftServer))

	/** The Minecraft versions a platform is available for, `null` while they are unknown. */
	function supportedVersions(loader: string): ReadonlySet<string> | null | 'all' {
		if (loader === 'paper') return paperSupportedVersionsQuery.data.value ?? null
		if (loader === 'purpur') return purpurSupportedVersionsQuery.data.value ?? null
		if (MOD_LOADERS.includes(loader)) return manifestGameVersions(manifestQuery.data.value)
		return 'all'
	}

	function resolveGameVersions(loader: string, showSnapshots: boolean): GameVersionOption[] {
		const supported = supportedVersions(loader)
		if (supported === null) return []
		return serverVersions.value
			.filter((version) => showSnapshots || version.version_type === 'release')
			.filter((version) => supported === 'all' || supported.has(version.version))
			.map((version) => ({ value: version.version, label: version.version }))
	}

	function resolveHasSnapshots(loader: string) {
		const supported = supportedVersions(loader)
		if (supported === null) return false
		return serverVersions.value.some(
			(version) =>
				version.version_type !== 'release' &&
				(supported === 'all' || supported.has(version.version)),
		)
	}

	function resolveLoaderVersions(loader: string, version: string): LoaderVersionEntry[] {
		if (loader === 'vanilla' || !version) return []
		if (loader === 'paper') {
			return (paperBuildsQuery.data.value?.builds ?? [])
				.toSorted((a, b) => b.id - a.id)
				.map((build): LoaderVersionEntry => {
					const channel = String(build.channel).toUpperCase()
					return {
						id: String(build.id),
						stable: build.channel === 'STABLE',
						label: `Build ${build.id}`,
						channelTag: channel === 'ALPHA' || channel === 'BETA' ? channel : undefined,
					}
				})
		}
		if (loader === 'purpur') {
			return (purpurBuildsQuery.data.value?.builds.all ?? [])
				.toSorted((a, b) => parseInt(b) - parseInt(a))
				.map((build) => ({ id: build, stable: true }))
		}
		const entries = manifestLoaderVersions(manifestQuery.data.value, version)
		return options.stableFirst ? stableFirst(entries) : entries
	}

	function onGameVersionHover(option: GameVersionOption) {
		if (platform.value === 'paper') {
			void queryClient.prefetchQuery({
				queryKey: ['paper-builds', option.value] as const,
				queryFn: () => client.paper.versions_v3.getBuilds(option.value),
				staleTime: STALE_MS,
			})
		} else if (platform.value === 'purpur') {
			void queryClient.prefetchQuery({
				queryKey: ['purpur-builds', option.value] as const,
				queryFn: () => client.purpur.versions_v2.getBuilds(option.value),
				staleTime: STALE_MS,
			})
		}
	}

	return { resolveGameVersions, resolveHasSnapshots, resolveLoaderVersions, onGameVersionHover }
}
