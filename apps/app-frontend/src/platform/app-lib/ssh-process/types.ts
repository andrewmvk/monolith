export interface SshProcessStatus {
	running: boolean
}

export type SshStopOutcome = 'stopped' | 'still_running'

export type SshRestartOutcome = { outcome: 'restarted' } | { outcome: 'still_running' }
