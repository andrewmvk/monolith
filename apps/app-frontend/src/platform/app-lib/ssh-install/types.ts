import type { SshUnsupportedReason } from '../ssh-content/types'

/** Whether a loader can be installed on a server, and why not when it cannot. */
export interface SshPlatformSupport {
	loader: string
	/** `null` when the loader can be installed. */
	unsupported: SshUnsupportedReason | null
	/** The name the installed jar gets, for the loaders that can be installed. */
	jar_name: string | null
}

/** The loader and versions to record for a server, or to install on it. */
export interface SshInstallationChange {
	loader: string | null
	game_version: string | null
	loader_version: string | null
}

export interface SshInstallReport {
	loader: string
	game_version: string
	loader_version: string | null
	/** The jar that was written, relative to the server's folder. */
	file_name: string
	bytes: number
}
