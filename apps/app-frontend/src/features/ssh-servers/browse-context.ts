const SSH_BROWSE_PREFIX = 'ssh:'

/**
 * The browse page reaches a server through the `sid` and `wid` query parameters, which only
 * Modrinth Hosting servers used so far. A self-hosted server uses its own id behind a prefix, so
 * every link that keeps `sid` keeps working, and the world id is a fixed placeholder since these
 * servers have no worlds to choose from.
 */
export const SSH_BROWSE_WORLD_ID = 'ssh'

/** The `sid` value that makes the browse page install into the self-hosted server `serverId`. */
export function toSshBrowseServerId(serverId: string): string {
	return `${SSH_BROWSE_PREFIX}${serverId}`
}

/** The id of the self-hosted server a `sid` value stands for, or `null` for a Hosting server. */
export function parseSshBrowseServerId(sid: string | null | undefined): string | null {
	if (!sid?.startsWith(SSH_BROWSE_PREFIX)) return null
	return sid.slice(SSH_BROWSE_PREFIX.length) || null
}
