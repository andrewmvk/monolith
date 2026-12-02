export interface SshProcessStatus {
	running: boolean
	pid: number | null
}

export interface SshStartReport {
	start_file: string
}

export type SshStopOutcome = 'stopped' | 'still_running'

export type SshRestartOutcome =
	| { outcome: 'restarted'; start_file: string }
	| { outcome: 'still_running' }
