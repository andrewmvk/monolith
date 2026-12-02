import { invoke } from '@tauri-apps/api/core'

import type { SshProcessStatus, SshRestartOutcome, SshStartReport, SshStopOutcome } from './types'

export function getSshProcessStatus(serverId: string): Promise<SshProcessStatus> {
	return invoke('plugin:ssh-process|ssh_process_status', { serverId })
}

export function startSshServer(serverId: string): Promise<SshStartReport> {
	return invoke('plugin:ssh-process|ssh_process_start', { serverId })
}

export function stopSshServer(serverId: string): Promise<SshStopOutcome> {
	return invoke('plugin:ssh-process|ssh_process_stop', { serverId })
}

export function killSshServer(serverId: string): Promise<SshStopOutcome> {
	return invoke('plugin:ssh-process|ssh_process_kill', { serverId })
}

export function restartSshServer(serverId: string): Promise<SshRestartOutcome> {
	return invoke('plugin:ssh-process|ssh_process_restart', { serverId })
}
