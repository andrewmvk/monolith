import { TrashIcon } from '@modrinth/assets'
import type { ConfirmModal } from '@modrinth/ui'
import { type Component, nextTick, ref } from 'vue'

import type { RelationEntry } from './content-relations'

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

/**
 * Drives one `ConfirmModal` as a question the caller can wait for. The modal reports hiding before
 * or after `proceed`, so a decision to cancel waits for both.
 */
export function useConfirmationModal() {
	const modal = ref<InstanceType<typeof ConfirmModal>>()
	const content = ref<ConfirmationContent>(EMPTY_CONTENT)
	let resolveConfirmation: ((confirmed: boolean) => void) | null = null
	let accepted = false

	function ask(next: ConfirmationContent) {
		content.value = next
		accepted = false
		return new Promise<boolean>((resolve) => {
			resolveConfirmation = resolve
			void nextTick(() => modal.value?.show())
		})
	}

	function accept() {
		accepted = true
		resolveConfirmation?.(true)
		resolveConfirmation = null
	}

	function hide() {
		void nextTick(() => {
			if (accepted) return
			resolveConfirmation?.(false)
			resolveConfirmation = null
		})
	}

	return { modal, content, ask, accept, hide }
}
