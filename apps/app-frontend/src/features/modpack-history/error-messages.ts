import {
	defineMessages,
	injectNotificationManager,
	type MessageDescriptor,
	useVIntl,
} from '@modrinth/ui'

import { describeSshError, sshErrorCode } from '@/features/ssh-servers/error-messages'

const messages = defineMessages({
	notFound: {
		id: 'modpack-history.error.not-found',
		defaultMessage: 'No changes are recorded for this modpack.',
	},
	unsupported: {
		id: 'modpack-history.error.unsupported',
		defaultMessage:
			'Customizations are not tracked for this modpack, because its owner decides what it contains.',
	},
	baselineMissing: {
		id: 'modpack-history.error.baseline-missing',
		defaultMessage:
			'Monolith does not have the original modpack to compare with right now. It comes back after the next install, update or swap of the modpack.',
	},
	applyFailed: {
		id: 'modpack-history.error.apply-failed',
		defaultMessage: 'The update did not finish.',
	},
})

const messageByCode: Record<string, MessageDescriptor> = {
	modpack_history_not_found: messages.notFound,
	modpack_history_unsupported: messages.unsupported,
	modpack_history_baseline_missing: messages.baselineMissing,
	modpack_history_apply_failed: messages.applyFailed,
}

const NOT_TRACKED_CODES = new Set([
	'modpack_history_not_found',
	'modpack_history_unsupported',
	'modpack_history_baseline_missing',
])

export function isNotTrackedError(error: unknown): boolean {
	const code = sshErrorCode(error)
	return code !== undefined && NOT_TRACKED_CODES.has(code)
}

function backendMessage(error: unknown): string | undefined {
	if (typeof error !== 'object' || error === null) return undefined
	const message: unknown = Reflect.get(error, 'message')
	return typeof message === 'string' ? message : undefined
}

export function describeModpackHistoryError(
	error: unknown,
	formatMessage: (message: MessageDescriptor) => string,
): string {
	const code = sshErrorCode(error)
	const descriptor = code ? messageByCode[code] : undefined
	if (!descriptor) return describeSshError(error, formatMessage)
	const message = backendMessage(error)
	const detail = code === 'modpack_history_apply_failed' && message ? ` ${message}` : ''
	return formatMessage(descriptor) + detail
}

export function useModpackHistoryFailureNotifier() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	return (title: string, error: unknown) => {
		if (sshErrorCode(error) === 'ssh_cancelled') return
		addNotification({
			title,
			text: describeModpackHistoryError(error, formatMessage),
			type: 'error',
		})
	}
}
