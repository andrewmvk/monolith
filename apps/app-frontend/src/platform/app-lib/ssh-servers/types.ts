export type SshAuthMethod = 'password' | 'key_file'

/** What a server offers, as found when the app last connected. `pty` is `null` until then. */
export interface SshCapabilities {
	sftp: boolean
	exec: boolean
	pty: boolean | null
}

/** A saved server. The secret itself is never returned, only whether one is set. */
export interface SshServer {
	id: string
	name: string
	host: string
	port: number
	username: string
	auth_method: SshAuthMethod
	private_key_path: string | null
	has_secret: boolean
	host_key_fingerprint: string | null
	remote_root: string
	capabilities: SshCapabilities | null
	/** The address players join with, as typed by the user. */
	join_address: string | null
	game_version: string | null
	/** A lowercase loader id such as `fabric`. */
	loader: string | null
	/** The version of the loader, such as `0.16.0` for Fabric. */
	loader_version: string | null
	/** The modpack the server was set up from, while it is still linked. */
	modpack: SshServerModpack | null
	/** The content revision of the update that was published last. */
	published_revision: number | null
	created: string
	modified: string
}

export interface SshServerModpack {
	source: 'modrinth' | 'curseforge' | 'file'
	project_id: string | null
	version_id: string | null
	name: string
	version_number: string | null
	/** The name of the `.mrpack` for a modpack that came from a file. */
	file_name: string | null
}

/** The password (or key passphrase) to store. `keep` leaves the stored secret unchanged. */
export type SshSecretChange = { type: 'keep' } | { type: 'clear' } | { type: 'set'; value: string }

export interface SshServerDraft {
	name: string
	host: string
	port: number
	username: string
	auth_method: SshAuthMethod
	private_key_path: string | null
	secret: SshSecretChange
	host_key_fingerprint: string | null
	remote_root: string
	/** Capabilities reported by a connection test of exactly these fields. */
	capabilities: SshCapabilities | null
	join_address: string | null
	game_version: string | null
	loader: string | null
	loader_version: string | null
}

/**
 * The outcome of a connection test. Host key problems are results so the user can be asked
 * whether to trust the key. Other failures reject with an error carrying a `code`.
 */
export type SshConnectionTest =
	| {
			status: 'success'
			host_key_fingerprint: string
			capabilities: SshCapabilities
	  }
	| { status: 'host_key_unknown'; host_key_fingerprint: string }
	| {
			status: 'host_key_changed'
			host_key_fingerprint: string
			expected_fingerprint: string
	  }
