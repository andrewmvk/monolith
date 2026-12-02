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

export type SshEvidenceField = 'loader' | 'game_version' | 'loader_version'

export type SshEvidenceSource =
	| 'manifest'
	| 'jar_version_json'
	| 'library_folder'
	| 'loader_folder'
	| 'config_file'
	| 'latest_log'
	| 'jar_name'

/** Where one of the detected values came from. */
export interface SshDetectionEvidence {
	field: SshEvidenceField
	source: SshEvidenceSource
	/** The file or folder, or the line of the log. */
	detail: string
}

/** What was found on a server. Every value is a suggestion until the user accepts it. */
export interface SshDetectedInstallation {
	loader: string | null
	game_version: string | null
	loader_version: string | null
	evidence: SshDetectionEvidence[]
}
