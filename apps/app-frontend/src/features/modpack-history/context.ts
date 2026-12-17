import { createContext } from '@modrinth/ui'
import type { Ref } from 'vue'

import type { ModpackChoices, ModpackUpdatePreview } from '@/platform/app-lib/modpack-history/types'

export interface ModpackReviewRequest {
	preview: ModpackUpdatePreview
	packName: string
	confirm: (choices: ModpackChoices) => Promise<void>
}

export interface ModpackReview {
	open: (request: ModpackReviewRequest) => void
}

export const [injectModpackReview, provideModpackReview] = createContext<ModpackReview>(
	'root',
	'modpackReview',
)

export function createModpackReview(handler: Ref<{ review: ModpackReview } | undefined>) {
	return {
		open: (request) => handler.value?.review.open(request),
	} satisfies ModpackReview
}
