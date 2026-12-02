import type { Labrinth } from '@modrinth/api-client'
import {
	type GameVersionOption,
	injectModrinthClient,
	injectTags,
	type LoaderVersionEntry,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type Ref } from 'vue'

import { get_loader_versions } from '@/helpers/metadata'
import type { Manifest } from '@/helpers/types'

/** The platforms a server can be recorded as, in the order the installation tab lists them. */
export const SSH_PLATFORMS = [
	'vanilla',
	'fabric',
	'neoforge',
	'forge',
	'quilt',
	'paper',
	'purpur',
	'spigot',
	'bukkit',
]

const MOD_LOADERS = ['fabric', 'forge', 'quilt', 'neoforge']
const PLATFORMS_WITHOUT_VERSION = ['vanilla', 'spigot', 'bukkit']
const LOADER_GAME_VERSION_PLACEHOLDER = '${modrinth.gameVersion}'
const MINECRAFT_SERVER_DOWNLOADS_START = Date.parse('2012-04-04T00:00:00Z')
const STALE_MS = 5 * 60 * 1000

/** Whether a platform has a loader version of its own, such as a Fabric version or a Paper build. */
export function platformHasLoaderVersion(platform: string) {
	return !PLATFORMS_WITHOUT_VERSION.includes(platform)
}

function toApiLoaderName(loader: string) {
	return loader === 'neoforge' ? 'neo' : loader
}

function supportsMinecraftServer(version: Labrinth.Tags.v2.GameVersion) {
	return Date.parse(version.date) >= MINECRAFT_SERVER_DOWNLOADS_START
}

/** Newest stable versions first, so the first entry is the one to default to. */
function stableFirst(entries: LoaderVersionEntry[]) {
	return [...entries.filter((entry) => entry.stable), ...entries.filter((entry) => !entry.stable)]
}

function manifestLoaderVersions(
	manifest: Manifest | undefined,
	gameVersion: string,
): LoaderVersionEntry[] {
	if (!manifest) return []
	const entry = manifest.gameVersions.find((item) => item.id === gameVersion)
	if (!entry) return []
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

/**
 * The versions a server can be set up with, per platform, the way the instance installation tab
 * lists them: only the Minecraft versions a loader supports, and the loader versions of the chosen
 * Minecraft version. Vanilla, Spigot and Bukkit take every Minecraft version that has a server
 * download. Loader manifests come from the app's launcher metadata; Paper and Purpur ask their own
 * download APIs for what they have.
 */
export function useInstallationCatalog(platform: Ref<string>, gameVersion: Ref<string>) {
	const client = injectModrinthClient()
	const tags = injectTags()
	const queryClient = useQueryClient()

	const apiLoader = computed(() =>
		MOD_LOADERS.includes(platform.value) ? toApiLoaderName(platform.value) : null,
	)

	const manifestQuery = useQuery({
		networkMode: 'always' as const,
		queryKey: computed(() => ['ssh-installation', 'loader-versions', apiLoader.value] as const),
		queryFn: () => get_loader_versions(apiLoader.value!) as Promise<Manifest>,
		enabled: computed(() => !!apiLoader.value),
		staleTime: STALE_MS,
	})

	const paperBuildsQuery = useQuery({
		networkMode: 'always' as const,
		queryKey: computed(() => ['paper-builds', gameVersion.value] as const),
		queryFn: () => client.paper.versions_v3.getBuilds(gameVersion.value),
		enabled: computed(() => platform.value === 'paper' && !!gameVersion.value),
		staleTime: STALE_MS,
	})

	const purpurBuildsQuery = useQuery({
		networkMode: 'always' as const,
		queryKey: computed(() => ['purpur-builds', gameVersion.value] as const),
		queryFn: () => client.purpur.versions_v2.getBuilds(gameVersion.value),
		enabled: computed(() => platform.value === 'purpur' && !!gameVersion.value),
		staleTime: STALE_MS,
	})

	const paperVersionsQuery = useQuery({
		networkMode: 'always' as const,
		queryKey: ['paper-supported-versions'] as const,
		queryFn: async () =>
			new Set(Object.values((await client.paper.versions_v3.getProject()).versions).flat()),
		enabled: computed(() => platform.value === 'paper'),
		staleTime: STALE_MS,
	})

	const purpurVersionsQuery = useQuery({
		networkMode: 'always' as const,
		queryKey: ['purpur-supported-versions'] as const,
		queryFn: async () => new Set((await client.purpur.versions_v2.getProject()).versions),
		enabled: computed(() => platform.value === 'purpur'),
		staleTime: STALE_MS,
	})

	/** The Minecraft versions the platform is available for, or `null` while they are unknown. */
	function supportedVersions(loader: string): Set<string> | null | 'all' {
		if (loader === 'paper') return paperVersionsQuery.data.value ?? null
		if (loader === 'purpur') return purpurVersionsQuery.data.value ?? null
		if (MOD_LOADERS.includes(loader)) return manifestGameVersions(manifestQuery.data.value)
		return 'all'
	}

	const serverVersions = computed(() => tags.gameVersions.value.filter(supportsMinecraftServer))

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
		if (!platformHasLoaderVersion(loader) || !version) return []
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
		return stableFirst(manifestLoaderVersions(manifestQuery.data.value, version))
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

	return {
		loading: computed(
			() =>
				manifestQuery.isLoading.value ||
				paperVersionsQuery.isLoading.value ||
				purpurVersionsQuery.isLoading.value,
		),
		resolveGameVersions,
		resolveHasSnapshots,
		resolveLoaderVersions,
		onGameVersionHover,
	}
}
