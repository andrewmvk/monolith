import { defineMessages, useVIntl } from '@modrinth/ui'

import type { ModpackChoices, ModpackUpdatePreview } from '@/platform/app-lib/modpack-history/types'

import { injectModpackReview } from './context'
import { isNotTrackedError, useModpackHistoryFailureNotifier } from './error-messages'

export type ReviewResult = 'proceed' | 'handled'

interface ReviewOptions {
	packName: string
	preview: () => Promise<ModpackUpdatePreview | null>
	apply: (choices: ModpackChoices) => Promise<void>
}

const messages = defineMessages({
	previewFailed: {
		id: 'modpack-history.review.preview-failed',
		defaultMessage: 'Could not compare your changes with the update',
	},
})

export function useModpackUpdateReview() {
	const review = injectModpackReview()
	const { formatMessage } = useVIntl()
	const notifyFailure = useModpackHistoryFailureNotifier()

	async function reviewBeforeUpdate(options: ReviewOptions): Promise<ReviewResult> {
		let preview: ModpackUpdatePreview | null
		try {
			preview = await options.preview()
		} catch (error) {
			if (isNotTrackedError(error)) return 'proceed'
			notifyFailure(formatMessage(messages.previewFailed), error)
			return 'handled'
		}
		if (!preview) return 'proceed'
		review.open({ preview, packName: options.packName, confirm: options.apply })
		return 'handled'
	}

	return { reviewBeforeUpdate }
}
