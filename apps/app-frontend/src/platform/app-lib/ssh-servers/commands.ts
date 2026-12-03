import { convertFileSrc, invoke } from '@tauri-apps/api/core'
import { homeDir, join } from '@tauri-apps/api/path'

import { pickLocalPaths } from '@/platform/native-paths'

import type { SshConnectionTest, SshServer, SshServerDraft } from './types'

export function listSshServers(): Promise<SshServer[]> {
	return invoke('plugin:ssh-servers|ssh_server_list')
}

export function getSshServer(id: string): Promise<SshServer | null> {
	return invoke('plugin:ssh-servers|ssh_server_get', { id })
}

export function createSshServer(draft: SshServerDraft): Promise<SshServer> {
	return invoke('plugin:ssh-servers|ssh_server_create', { draft })
}

export function updateSshServer(id: string, draft: SshServerDraft): Promise<SshServer> {
	return invoke('plugin:ssh-servers|ssh_server_update', { id, draft })
}

export function deleteSshServer(id: string): Promise<void> {
	return invoke('plugin:ssh-servers|ssh_server_delete', { id })
}

/** Tests unsaved fields. `serverId` lets an edit reuse the secret stored for that server. */
export function testSshConnection(
	serverId: string | null,
	draft: SshServerDraft,
): Promise<SshConnectionTest> {
	return invoke('plugin:ssh-servers|ssh_server_test_connection', { serverId, draft })
}

/** Stores `fingerprint` as the trusted host key of a saved server. */
export function trustSshHostKey(id: string, fingerprint: string): Promise<SshServer> {
	return invoke('plugin:ssh-servers|ssh_server_trust_host_key', { id, fingerprint })
}

/**
 * Reads `server-icon.png` from the server's folder over SFTP into the app's icon cache and
 * returns its asset URL, or `null` when the server has no icon.
 */
export async function getSshServerIcon(id: string): Promise<string | null> {
	const path = await invoke<string | null>('plugin:ssh-servers|ssh_server_icon', { id })
	return path ? convertFileSrc(path) : null
}

/**
 * The icon the server had when it was last read, as an asset URL, without connecting to it.
 * `null` when it was never read or has none.
 */
export async function getCachedSshServerIcon(id: string): Promise<string | null> {
	const path = await invoke<string | null>('plugin:ssh-servers|ssh_server_cached_icon', { id })
	return path ? convertFileSrc(path) : null
}

/** Opens a native file dialog in `~/.ssh` and returns the chosen private key path. */
export async function selectPrivateKeyFile(title: string): Promise<string | null> {
	const defaultPath = await homeDir()
		.then((home) => join(home, '.ssh'))
		.catch(() => undefined)
	const [selected] = await pickLocalPaths('files', undefined, { title, defaultPath })
	return selected ?? null
}
