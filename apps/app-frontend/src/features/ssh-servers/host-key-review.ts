import type {
	SshConnectionTest,
	SshServer,
	SshServerDraft,
} from '@/platform/app-lib/ssh-servers/types'

import type { HostKeyPromptRequest } from './host-key-prompt.vue'

/** A draft that tests or saves `server` exactly as it is, keeping its stored secret. */
export function serverDraft(server: SshServer): SshServerDraft {
	return {
		name: server.name,
		host: server.host,
		port: server.port,
		username: server.username,
		auth_method: server.auth_method,
		private_key_path: server.private_key_path,
		secret: { type: 'keep' },
		host_key_fingerprint: server.host_key_fingerprint,
		remote_root: server.remote_root,
		capabilities: server.capabilities,
		join_address: server.join_address,
		game_version: server.game_version,
		loader: server.loader,
		loader_version: server.loader_version,
	}
}

/** What to ask the user when a connection test stopped at a host key that is not trusted. */
export function hostKeyPromptRequest(
	host: string,
	port: number,
	result: Exclude<SshConnectionTest, { status: 'success' }>,
): HostKeyPromptRequest {
	return {
		host,
		port,
		fingerprint: result.host_key_fingerprint,
		expectedFingerprint:
			result.status === 'host_key_changed' ? result.expected_fingerprint : undefined,
	}
}
