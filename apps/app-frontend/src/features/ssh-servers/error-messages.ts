import {
	defineMessages,
	injectNotificationManager,
	type MessageDescriptor,
	useVIntl,
} from '@modrinth/ui'

import type { SshEventError } from '@/platform/app-lib/ssh-console/types'

export type SshErrorGroup =
	| 'connection'
	| 'hostKey'
	| 'login'
	| 'access'
	| 'file'
	| 'rcon'
	| 'rconDisabled'
	| 'rconAuth'
	| 'rconTunnel'
	| 'rconUnreachable'
	| 'shell'
	| 'serverProcess'
	| 'cancelled'
	| 'other'

const messages: Record<SshErrorGroup, MessageDescriptor> = defineMessages({
	connection: {
		id: 'app.ssh-servers.error.connection',
		defaultMessage: 'Could not reach the server. Check the host and the port, and that SSH is on.',
	},
	hostKey: {
		id: 'app.ssh-servers.error.host-key',
		defaultMessage:
			'The host key of this server is not trusted yet, or it changed. Review the host key before you continue.',
	},
	login: {
		id: 'app.ssh-servers.error.login',
		defaultMessage:
			'Could not sign in. Check the username, the password or key, and the key passphrase.',
	},
	access: {
		id: 'app.ssh-servers.error.access',
		defaultMessage:
			'The server does not allow this. It may not offer SFTP, or this account may not have the rights.',
	},
	file: {
		id: 'app.ssh-servers.error.file',
		defaultMessage:
			'The file or folder could not be used. It may be missing, already exist, be too large, have an invalid name or path, or the server may be out of space.',
	},
	rcon: {
		id: 'app.ssh-servers.error.rcon',
		defaultMessage: 'The server could not run the command.',
	},
	rconDisabled: {
		id: 'app.ssh-servers.error.rcon-disabled',
		defaultMessage:
			'RCON is off on this server. Set enable-rcon=true and an rcon.password in the server properties, then restart the server.',
	},
	rconAuth: {
		id: 'app.ssh-servers.error.rcon-auth',
		defaultMessage:
			'The server rejected the RCON password. Check rcon.password in the server properties. The server only reads a changed password when it starts.',
	},
	rconTunnel: {
		id: 'app.ssh-servers.error.rcon-tunnel',
		defaultMessage:
			'The SSH host does not allow port forwarding, which Monolith needs to reach RCON safely. Allow it on the host (AllowTcpForwarding yes in sshd_config), or publish the RCON port on a local network.',
	},
	rconUnreachable: {
		id: 'app.ssh-servers.error.rcon-unreachable',
		defaultMessage:
			'Could not reach the RCON port. Check that the server is running and that rcon.port matches the port it listens on.',
	},
	shell: {
		id: 'app.ssh-servers.error.shell',
		defaultMessage:
			'This SSH account is not allowed to run commands or open a terminal, so those features are off.',
	},
	serverProcess: {
		id: 'app.ssh-servers.error.server-process',
		defaultMessage: 'The server could not be started or stopped.',
	},
	outputHint: {
		id: 'app.ssh-servers.error.output-hint',
		defaultMessage: 'The full output is in logs/monolith.out.',
	},
	cancelled: {
		id: 'app.ssh-servers.error.cancelled',
		defaultMessage: 'The transfer was cancelled.',
	},
	other: {
		id: 'app.ssh-servers.error.other',
		defaultMessage: 'The action failed.',
	},
})

const groupByCode: Record<string, SshErrorGroup | undefined> = {
	ssh_connection_failed: 'connection',
	ssh_disconnected: 'connection',
	ssh_host_key_unknown: 'hostKey',
	ssh_host_key_changed: 'hostKey',
	ssh_auth_failed: 'login',
	ssh_secret_missing: 'login',
	ssh_secret_unreadable: 'login',
	ssh_key_file_unreadable: 'login',
	ssh_key_passphrase_required: 'login',
	ssh_key_invalid: 'login',
	ssh_sftp_unavailable: 'access',
	ssh_permission_denied: 'access',
	ssh_path_not_found: 'file',
	ssh_path_exists: 'file',
	ssh_not_a_directory: 'file',
	ssh_no_space: 'file',
	ssh_invalid_path: 'file',
	ssh_file_too_large: 'file',
	ssh_not_utf8: 'file',
	ssh_local_file: 'file',
	ssh_archive_invalid: 'file',
	ssh_rcon_disabled: 'rconDisabled',
	ssh_rcon_auth_failed: 'rconAuth',
	ssh_rcon_unreachable: 'rconUnreachable',
	ssh_rcon_tunnel_refused: 'rconTunnel',
	ssh_rcon_failed: 'rcon',
	ssh_shell_unavailable: 'shell',
	ssh_exec_unavailable: 'shell',
	ssh_pty_unavailable: 'shell',
	ssh_start_file_missing: 'serverProcess',
	ssh_start_installer_only: 'serverProcess',
	ssh_server_start_failed: 'serverProcess',
	ssh_server_eula_not_accepted: 'serverProcess',
	ssh_server_running: 'serverProcess',
	ssh_exec_timed_out: 'serverProcess',
	ssh_command_failed: 'serverProcess',
	ssh_server_installing: 'serverProcess',
	ssh_terminal_closed: 'other',
	ssh_cancelled: 'cancelled',
	ssh_sftp_failed: 'other',
	ssh_install_unsupported: 'other',
	ssh_install_unavailable: 'other',
	ssh_install_checksum: 'other',
	ssh_invalid_input: 'other',
	ssh_server_not_found: 'other',
	ssh_content_duplicate: 'other',
}

const groupsWithoutDetail: readonly SshErrorGroup[] = [
	'hostKey',
	'cancelled',
	'rconDisabled',
	'rconAuth',
	'rconTunnel',
]

/** What the app's errors carry: the stable `ssh_*` code and the backend message. */
interface ErrorFields {
	code?: string
	message?: string
}

/** Narrows a caught value, which can be anything, to the fields an app error carries. */
function errorFields(error: unknown): ErrorFields {
	if (typeof error !== 'object' || error === null) return {}
	const code: unknown = Reflect.get(error, 'code')
	const message: unknown = Reflect.get(error, 'message')
	return {
		code: typeof code === 'string' ? code : undefined,
		message: typeof message === 'string' ? message : undefined,
	}
}

export function sshErrorCode(error: unknown): string | undefined {
	return errorFields(error).code
}

const capabilityDeniedGroups: readonly SshErrorGroup[] = ['shell']

/** The host does not allow commands or a terminal (any more), so the server has to be read again. */
export function isSshCapabilityDenied(error: unknown): boolean {
	const group = sshErrorGroup(error)
	return group !== undefined && capabilityDeniedGroups.includes(group)
}

/** Narrows a caught value to an error that has both a code and a message. */
export function toSshEventError(error: unknown): SshEventError | null {
	const { code, message } = errorFields(error)
	return code !== undefined && message !== undefined ? { code, message } : null
}

/** The group of messages a caught value belongs to, if its code is known. */
export function sshErrorGroup(error: unknown): SshErrorGroup | undefined {
	const code = sshErrorCode(error)
	return code === undefined ? undefined : groupByCode[code]
}

/** Whether the server cannot be reached or used at all, rather than one operation failing. */
export function isSshConnectionProblem(error: unknown): boolean {
	const group = sshErrorGroup(error)
	return (
		group === 'connection' ||
		group === 'hostKey' ||
		group === 'login' ||
		sshErrorCode(error) === 'ssh_sftp_unavailable'
	)
}

const MAX_DETAIL_LENGTH = 200
const KEY_LINE = /caused by|exception|error|fatal|illegal|not found|no such|cannot|failed/i
const STACK_FRAME = /^\s*(at |\.\.\. \d+ more)/

/**
 * Shortens a message that carries the output of a process to its introduction and the one line
 * that says what went wrong: the last line that names an error, else the last line. A notification
 * has no room for a whole stack trace. Returns `undefined` when the message is already short.
 */
function condenseProcessOutput(message: string): string | undefined {
	if (!message.includes('\n') && message.length <= MAX_DETAIL_LENGTH) return undefined
	const [first, ...rest] = message.split('\n')
	const split = first.indexOf(': ')
	const intro = split === -1 ? first : first.slice(0, split)
	const lines = [split === -1 ? '' : first.slice(split + 2), ...rest]
		.map((line) => line.trim())
		.filter((line) => line && !STACK_FRAME.test(line))
	const key = [...lines].reverse().find((line) => KEY_LINE.test(line)) ?? lines[lines.length - 1]
	if (!key) return intro
	const shown = key.length > MAX_DETAIL_LENGTH ? `${key.slice(0, MAX_DETAIL_LENGTH)}…` : key
	return `${intro}: ${shown}`
}

/** The localized message for the group of an error code, or the backend message if unknown. */
export function describeSshError(
	error: unknown,
	formatMessage: (message: MessageDescriptor) => string,
): string {
	const { message } = errorFields(error)
	const group = sshErrorGroup(error)
	if (!group) return message ?? String(error)
	if (!message || groupsWithoutDetail.includes(group)) return formatMessage(messages[group])
	const condensed = condenseProcessOutput(message)
	if (condensed === undefined) return `${formatMessage(messages[group])} (${message})`
	return `${formatMessage(messages[group])} (${condensed}) ${formatMessage(messages.outputHint)}`
}

/** Returns a function that reports a failed action with a notification, unless it was cancelled. */
export function useSshFailureNotifier() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	return (title: string, error: unknown) => {
		if (sshErrorCode(error) === 'ssh_cancelled') return
		addNotification({ title, text: describeSshError(error, formatMessage), type: 'error' })
	}
}
