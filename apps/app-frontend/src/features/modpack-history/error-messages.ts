import {
	defineMessages,
	injectNotificationManager,
	type MessageDescriptor,
	useVIntl,
} from '@modrinth/ui'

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
	instanceRunning: {
		id: 'modpack-history.error.instance-running',
		defaultMessage: 'Stop the game before undoing a change.',
	},
})

const messageByCode: Record<string, MessageDescriptor> = {
	modpack_history_not_found: messages.notFound,
	modpack_history_unsupported: messages.unsupported,
	modpack_history_baseline_missing: messages.baselineMissing,
	modpack_history_apply_failed: messages.applyFailed,
	modpack_history_instance_running: messages.instanceRunning,
}

const NOT_TRACKED_CODES = new Set([
	'modpack_history_not_found',
	'modpack_history_unsupported',
	'modpack_history_baseline_missing',
])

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

export function isNotTrackedError(error: unknown): boolean {
	const { code } = errorFields(error)
	return code !== undefined && NOT_TRACKED_CODES.has(code)
}

export function describeModpackHistoryError(
	error: unknown,
	formatMessage: (message: MessageDescriptor) => string,
): string {
	const { code, message } = errorFields(error)
	const descriptor = code ? messageByCode[code] : undefined
	if (!descriptor) return message ?? String(error)
	const detail = code === 'modpack_history_apply_failed' && message ? ` ${message}` : ''
	return formatMessage(descriptor) + detail
}

export function useModpackHistoryFailureNotifier() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	return (title: string, error: unknown) => {
		if (errorFields(error).code === 'ssh_cancelled') return
		addNotification({
			title,
			text: describeModpackHistoryError(error, formatMessage),
			type: 'error',
		})
	}
}
