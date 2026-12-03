import type { SshContentKind } from '@/platform/app-lib/ssh-content/types'

interface SshPlatformInfo {
	/** The kind of content the browse and upload actions work with on this platform. */
	content: SshContentKind
	/** Whether the platform has a loader version of its own, such as a Fabric version or a Paper build. */
	hasLoaderVersion: boolean
	/** Whether the platform is a mod loader, which Modrinth lists in the loaders of a version. */
	modLoader: boolean
}

/**
 * Every platform a server can be recorded as, in the order the installation tab lists them. The
 * rest of the platform lists and rules derive from this table.
 */
const PLATFORM_INFO = {
	vanilla: { content: 'datapack', hasLoaderVersion: false, modLoader: false },
	fabric: { content: 'mod', hasLoaderVersion: true, modLoader: true },
	neoforge: { content: 'mod', hasLoaderVersion: true, modLoader: true },
	forge: { content: 'mod', hasLoaderVersion: true, modLoader: true },
	quilt: { content: 'mod', hasLoaderVersion: true, modLoader: true },
	paper: { content: 'plugin', hasLoaderVersion: true, modLoader: false },
	purpur: { content: 'plugin', hasLoaderVersion: true, modLoader: false },
	spigot: { content: 'plugin', hasLoaderVersion: false, modLoader: false },
	bukkit: { content: 'plugin', hasLoaderVersion: false, modLoader: false },
} as const satisfies Record<string, SshPlatformInfo>

type SshPlatformId = keyof typeof PLATFORM_INFO

export const SSH_PLATFORMS = Object.keys(PLATFORM_INFO) as SshPlatformId[]

/** The mod loaders, which a server can run mods on, in the order they are looked for. */
export const SSH_MOD_LOADERS = SSH_PLATFORMS.filter((id) => PLATFORM_INFO[id].modLoader)

function infoOf(platform: string | null | undefined): SshPlatformInfo | undefined {
	return PLATFORM_INFO[platform?.toLowerCase() as SshPlatformId]
}

export function isModLoader(platform: string): boolean {
	return infoOf(platform)?.modLoader ?? false
}

/** Whether a platform has a loader version of its own, such as a Fabric version or a Paper build. */
export function platformHasLoaderVersion(platform: string): boolean {
	return infoOf(platform)?.hasLoaderVersion ?? true
}

/** The kind of content the browse and upload actions work with, by the loader the server runs. */
export function contentKindForLoader(loader: string | null | undefined): SshContentKind {
	return infoOf(loader)?.content ?? 'mod'
}
