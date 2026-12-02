/** What the console of a saved server can do, from its properties and log file. */
export interface SshConsoleCapabilities {
	/** The log file exists, so it can be followed. */
	logs: boolean
	/** RCON is enabled and has a password, so commands can be sent. */
	rcon_configured: boolean
	/** The game port the server listens on. */
	server_port: number
}

/** The result of pinging a server. An offline server is a result, not an error. */
export interface SshServerStatus {
	/** The address that was pinged. */
	address: string
	online: boolean
	players_online: number | null
	players_max: number | null
	motd: string | null
	version: string | null
	latency_ms: number | null
}

/**
 * The load of a server, measured on its host. A server that is not running is a result with
 * zeros, not an error.
 */
export interface SshServerMetrics {
	/** The host offers what is needed to measure the server; when it does not, the rest is empty. */
	available: boolean
	/** A process of the server was found. */
	running: boolean
	/** The share of the host's CPU time the server uses, from 0 to 100. */
	cpu_percent: number
	ram_usage_bytes: number
	/** The host's memory, or the cgroup limit when that is smaller. */
	ram_total_bytes: number
	/** The size of the server folder, once it has been measured. */
	storage_usage_bytes: number | null
}

/** An error with the `code` that the rest of the app's errors carry. */
export interface SshEventError {
	code: string
	message: string
}

export type SshLogTailEvent =
	/** The server can be reached and the tail is running. */
	| { type: 'live' }
	/** New lines. With `reset`, they replace everything shown so far. */
	| { type: 'lines'; lines: string[]; reset: boolean }
	/** The server has no log file (yet). */
	| { type: 'missing' }
	/** The server cannot be reached right now; the tail keeps trying. */
	| { type: 'reconnecting'; error: SshEventError }
	/** The tail stopped because retrying cannot help, for example a changed host key. */
	| { type: 'failed'; error: SshEventError }
