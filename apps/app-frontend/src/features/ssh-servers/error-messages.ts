import {
	defineMessages,
	injectNotificationManager,
	type MessageDescriptor,
	useVIntl,
} from '@modrinth/ui'

import type { SshEventError } from '@/platform/app-lib/ssh-console/types'

const messages = defineMessages({
	authFailed: {
		id: 'app.ssh-servers.error.auth-failed',
		defaultMessage:
			'The server rejected these credentials. Check the username and the password or key.',
	},
	keyPassphraseRequired: {
		id: 'app.ssh-servers.error.key-passphrase-required',
		defaultMessage: 'This private key is encrypted. Enter its passphrase.',
	},
	keyInvalid: {
		id: 'app.ssh-servers.error.key-invalid',
		defaultMessage:
			'This file is not a supported private key, or the passphrase is wrong. OpenSSH, PEM and PuTTY (.ppk) keys are supported.',
	},
	keyFileUnreadable: {
		id: 'app.ssh-servers.error.key-file-unreadable',
		defaultMessage: 'The private key file could not be read. Check that it still exists.',
	},
	connectionFailed: {
		id: 'app.ssh-servers.error.connection-failed',
		defaultMessage:
			'Could not reach the server. Check the host and port, and that SSH is enabled on it.',
	},
	secretUnreadable: {
		id: 'app.ssh-servers.error.secret-unreadable',
		defaultMessage:
			'The saved password cannot be read on this device. Edit the server and enter it again.',
	},
	secretMissing: {
		id: 'app.ssh-servers.error.secret-missing',
		defaultMessage: 'No password is saved for this server. Edit the server and enter it.',
	},
	hostKeyUnknown: {
		id: 'app.ssh-servers.error.host-key-unknown',
		defaultMessage: 'The identity of this server has not been trusted yet.',
	},
	hostKeyChanged: {
		id: 'app.ssh-servers.error.host-key-changed',
		defaultMessage:
			'This server presented a different host key than the one you trusted. Someone may be intercepting the connection.',
	},
	sftpUnavailable: {
		id: 'app.ssh-servers.error.sftp-unavailable',
		defaultMessage: 'This server does not provide SFTP, so its files cannot be managed.',
	},
	disconnected: {
		id: 'app.ssh-servers.error.disconnected',
		defaultMessage: 'The connection to the server was lost.',
	},
	pathNotFound: {
		id: 'app.ssh-servers.error.path-not-found',
		defaultMessage: 'That file or folder does not exist on the server.',
	},
	permissionDenied: {
		id: 'app.ssh-servers.error.permission-denied',
		defaultMessage: 'The server denied access. This account may not be allowed to do that.',
	},
	pathExists: {
		id: 'app.ssh-servers.error.path-exists',
		defaultMessage: 'Something with that name already exists on the server.',
	},
	notADirectory: {
		id: 'app.ssh-servers.error.not-a-directory',
		defaultMessage: 'That is not a folder.',
	},
	noSpace: {
		id: 'app.ssh-servers.error.no-space',
		defaultMessage: 'The server has no space left, or this account is over its quota.',
	},
	invalidPath: {
		id: 'app.ssh-servers.error.invalid-path',
		defaultMessage:
			'That path is not allowed. Items must stay inside the server folder, and names cannot contain slashes.',
	},
	fileTooLarge: {
		id: 'app.ssh-servers.error.file-too-large',
		defaultMessage: 'This file is too large to open here. Download it instead.',
	},
	cancelled: {
		id: 'app.ssh-servers.error.cancelled',
		defaultMessage: 'The transfer was cancelled.',
	},
	sftpFailed: {
		id: 'app.ssh-servers.error.sftp-failed',
		defaultMessage: 'The server reported an error.',
	},
	localFile: {
		id: 'app.ssh-servers.error.local-file',
		defaultMessage: 'A file on this computer could not be used.',
	},
	archiveInvalid: {
		id: 'app.ssh-servers.error.archive-invalid',
		defaultMessage: 'This archive could not be read or contains unsafe paths.',
	},
	notUtf8: {
		id: 'app.ssh-servers.error.not-utf8',
		defaultMessage:
			'This file is not valid UTF-8 text, so it cannot be saved from the editor without damaging it.',
	},
	rconDisabled: {
		id: 'app.ssh-servers.error.rcon-disabled',
		defaultMessage:
			'RCON is not enabled on this server. Set enable-rcon and an rcon.password in its properties.',
	},
	rconAuthFailed: {
		id: 'app.ssh-servers.error.rcon-auth-failed',
		defaultMessage: 'The server rejected its RCON password. Check rcon.password in its properties.',
	},
	rconUnreachable: {
		id: 'app.ssh-servers.error.rcon-unreachable',
		defaultMessage: 'Could not reach the RCON port of the server.',
	},
	rconTunnelRefused: {
		id: 'app.ssh-servers.error.rcon-tunnel-refused',
		defaultMessage:
			'The SSH host does not allow port forwarding, which commands need so the RCON password is not sent unencrypted. Allow TCP forwarding for this account.',
	},
	rconFailed: {
		id: 'app.ssh-servers.error.rcon-failed',
		defaultMessage: 'The command could not be run.',
	},
	installUnsupported: {
		id: 'app.ssh-servers.error.install-unsupported',
		defaultMessage:
			'This loader cannot be installed from here, since that needs Java to run on the server.',
	},
	installUnavailable: {
		id: 'app.ssh-servers.error.install-unavailable',
		defaultMessage: 'The official source has no server download for this version.',
	},
	installChecksum: {
		id: 'app.ssh-servers.error.install-checksum',
		defaultMessage:
			'The downloaded server file is damaged, so it was not put on the server. Try again.',
	},
	invalidInput: {
		id: 'app.ssh-servers.error.invalid-input',
		defaultMessage: 'One of the details is not valid.',
	},
	serverNotFound: {
		id: 'app.ssh-servers.error.server-not-found',
		defaultMessage: 'This server no longer exists in Monolith.',
	},
	contentDuplicate: {
		id: 'app.ssh-servers.error.content-duplicate',
		defaultMessage: 'This looks like it is already installed on the server.',
	},
})

const messageByCode: Record<string, MessageDescriptor> = {
	ssh_auth_failed: messages.authFailed,
	ssh_key_passphrase_required: messages.keyPassphraseRequired,
	ssh_key_invalid: messages.keyInvalid,
	ssh_key_file_unreadable: messages.keyFileUnreadable,
	ssh_connection_failed: messages.connectionFailed,
	ssh_secret_unreadable: messages.secretUnreadable,
	ssh_secret_missing: messages.secretMissing,
	ssh_host_key_unknown: messages.hostKeyUnknown,
	ssh_host_key_changed: messages.hostKeyChanged,
	ssh_sftp_unavailable: messages.sftpUnavailable,
	ssh_disconnected: messages.disconnected,
	ssh_path_not_found: messages.pathNotFound,
	ssh_permission_denied: messages.permissionDenied,
	ssh_path_exists: messages.pathExists,
	ssh_not_a_directory: messages.notADirectory,
	ssh_no_space: messages.noSpace,
	ssh_invalid_path: messages.invalidPath,
	ssh_file_too_large: messages.fileTooLarge,
	ssh_cancelled: messages.cancelled,
	ssh_sftp_failed: messages.sftpFailed,
	ssh_local_file: messages.localFile,
	ssh_archive_invalid: messages.archiveInvalid,
	ssh_not_utf8: messages.notUtf8,
	ssh_rcon_disabled: messages.rconDisabled,
	ssh_rcon_auth_failed: messages.rconAuthFailed,
	ssh_rcon_unreachable: messages.rconUnreachable,
	ssh_rcon_tunnel_refused: messages.rconTunnelRefused,
	ssh_rcon_failed: messages.rconFailed,
	ssh_install_unsupported: messages.installUnsupported,
	ssh_install_unavailable: messages.installUnavailable,
	ssh_install_checksum: messages.installChecksum,
	ssh_invalid_input: messages.invalidInput,
	ssh_server_not_found: messages.serverNotFound,
	ssh_content_duplicate: messages.contentDuplicate,
}

/** Codes whose backend message carries details worth showing next to the localized text. */
const codesWithDetail = new Set([
	'ssh_connection_failed',
	'ssh_sftp_failed',
	'ssh_local_file',
	'ssh_archive_invalid',
	'ssh_rcon_unreachable',
	'ssh_rcon_failed',
	'ssh_invalid_input',
])

/** Codes that mean the server cannot be reached or used at all, rather than one operation failing. */
const connectionProblemCodes = new Set([
	'ssh_host_key_unknown',
	'ssh_host_key_changed',
	'ssh_auth_failed',
	'ssh_connection_failed',
	'ssh_disconnected',
	'ssh_sftp_unavailable',
	'ssh_secret_missing',
	'ssh_secret_unreadable',
	'ssh_key_passphrase_required',
	'ssh_key_invalid',
	'ssh_key_file_unreadable',
])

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

/** Narrows a caught value to an error that has both a code and a message. */
export function toSshEventError(error: unknown): SshEventError | null {
	const { code, message } = errorFields(error)
	return code !== undefined && message !== undefined ? { code, message } : null
}

export function isSshConnectionProblem(error: unknown): boolean {
	const code = sshErrorCode(error)
	return code !== undefined && connectionProblemCodes.has(code)
}

/** The localized message for a known SSH error code, or the backend message otherwise. */
export function describeSshError(
	error: unknown,
	formatMessage: (message: MessageDescriptor) => string,
): string {
	const { code, message } = errorFields(error)
	const descriptor = code ? messageByCode[code] : undefined
	if (descriptor) {
		const detail = codesWithDetail.has(code ?? '') && message ? ` (${message})` : ''
		return formatMessage(descriptor) + detail
	}
	return message ?? String(error)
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
