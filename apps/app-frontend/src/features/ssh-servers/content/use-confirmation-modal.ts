import { TrashIcon } from '@modrinth/assets'
import type { ConfirmModal } from '@modrinth/ui'
import { type Component, nextTick, ref } from 'vue'

import type { RelationEntry } from '@/shared/components/content-relations/types'
import { createConfirmation } from '@/shared/composables/create-confirmation'

/** What the plain confirmation modal of the content tab shows for one question. */
export interface ConfirmationContent {
	title: string
	description: string
	proceedLabel: string
	proceedIcon: Component
	danger: boolean
	/** The enabled content that needs what is being changed. Empty shows nothing. */
	requiredBy: RelationEntry[]
}

const EMPTY_CONTENT: ConfirmationContent = {
	title: '',
	description: '',
	proceedLabel: '',
	proceedIcon: TrashIcon,
	danger: true,
	requiredBy: [],
}

/** Drives one `ConfirmModal` as a question the caller can wait for. */
export function useConfirmationModal() {
	const modal = ref<InstanceType<typeof ConfirmModal>>()
	const confirmation = createConfirmation(EMPTY_CONTENT)

	function ask(next: ConfirmationContent) {
		const answer = confirmation.ask(next)
		void nextTick(() => modal.value?.show())
		return answer
	}

	return {
		modal,
		content: confirmation.content,
		ask,
		accept: confirmation.accept,
		hide: confirmation.decline,
	}
}
