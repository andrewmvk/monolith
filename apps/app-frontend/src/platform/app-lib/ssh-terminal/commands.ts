import { Channel, invoke } from '@tauri-apps/api/core'

import type { SshTerminalEvent } from './types'

export function openSshTerminal(
	serverId: string,
	cols: number,
	rows: number,
	beforePrompt: string | null,
	onEvent: (event: SshTerminalEvent) => void,
): Promise<void> {
	return invoke('plugin:ssh-terminal|ssh_terminal_open', {
		serverId,
		cols,
		rows,
		beforePrompt,
		onEvent: new Channel<SshTerminalEvent>(onEvent),
	})
}

export function writeSshTerminal(serverId: string, data: string): Promise<void> {
	return invoke('plugin:ssh-terminal|ssh_terminal_write', { serverId, data })
}

export function resizeSshTerminal(serverId: string, cols: number, rows: number): Promise<void> {
	return invoke('plugin:ssh-terminal|ssh_terminal_resize', { serverId, cols, rows })
}

export function detachSshTerminal(serverId: string): Promise<void> {
	return invoke('plugin:ssh-terminal|ssh_terminal_detach', { serverId })
}

export function closeSshTerminal(serverId: string): Promise<void> {
	return invoke('plugin:ssh-terminal|ssh_terminal_close', { serverId })
}
