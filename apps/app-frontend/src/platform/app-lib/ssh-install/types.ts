import type { SshUnsupportedReason } from '../ssh-content/types'

/** Whether a loader can be installed on a server, and why not when it cannot. */
export interface SshPlatformSupport {
	loader: string
	/** `null` when the loader can be installed. */
	unsupported: SshUnsupportedReason | null
	/** The name the installed jar gets, for the loaders that are a single jar. */
	jar_name: string | null
	/** Whether the installer is downloaded instead of a server jar. */
	installer_only: boolean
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
	/** The jar that was written, or the installer that was downloaded. */
	file_name: string
	/** Whether `file_name` is an installer and not a server jar. */
	installer_only: boolean
	/** Whether a `start.sh` for the jar or the installer was written. */
	start_script: boolean
	bytes: number
}
