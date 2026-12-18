import { Channel, invoke } from '@tauri-apps/api/core'

import type {
	SshConsoleCapabilities,
	SshLogTailEvent,
	SshServerMetrics,
	SshServerStatus,
} from './types'

export function getSshConsoleCapabilities(serverId: string): Promise<SshConsoleCapabilities> {
	return invoke('plugin:ssh-console|ssh_console_capabilities', { serverId })
}

/** Pings the server. `serverPort` is its game port, used when it has no join address. */
export function getSshServerStatus(
	serverId: string,
	serverPort: number | null,
): Promise<SshServerStatus> {
	return invoke('plugin:ssh-console|ssh_console_status', { serverId, serverPort })
}

/** The CPU, memory and storage the server uses, read from its host without a shell. */
export function getSshServerMetrics(serverId: string): Promise<SshServerMetrics> {
	return invoke('plugin:ssh-console|ssh_console_metrics', { serverId })
}

/**
 * Starts following the server's log, replacing a tail that is running for the same server.
 * Events keep arriving until the tail is stopped.
 */
export function startSshLogTail(
	serverId: string,
	onEvent: (event: SshLogTailEvent) => void,
): Promise<void> {
	return invoke('plugin:ssh-console|ssh_console_tail_start', {
		serverId,
		onEvent: new Channel<SshLogTailEvent>(onEvent),
	})
}

export function stopSshLogTail(serverId: string): Promise<void> {
	return invoke('plugin:ssh-console|ssh_console_tail_stop', { serverId })
}

/** The last lines of the server's log, read once. Empty when the log does not exist. */
export function getSshLogSnapshot(serverId: string): Promise<string[]> {
	return invoke('plugin:ssh-console|ssh_console_log_snapshot', { serverId })
}

/** Runs a command through RCON and resolves to its output. */
export function sendSshCommand(serverId: string, command: string): Promise<string> {
	return invoke('plugin:ssh-console|ssh_console_send_command', { serverId, command })
}
