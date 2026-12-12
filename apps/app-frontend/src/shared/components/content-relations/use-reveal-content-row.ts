import { nextTick, onScopeDispose, ref } from 'vue'

const HIGHLIGHT_MS = 3000
const FOCUS_SETTLE_FRAMES = 3
const FOCUS_MAX_FRAMES = 40

function nextFrame() {
	return new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))
}

/**
 * Moves keyboard focus to a row of the content table once it has been scrolled into view. The
 * table is virtualized, so the row can take a few frames to exist.
 */
async function focusRow(id: string) {
	for (let frame = 0; frame < FOCUS_MAX_FRAMES; frame += 1) {
		await nextFrame()
		if (frame < FOCUS_SETTLE_FRAMES) continue
		const row = document.querySelector(`[data-content-card-item="${CSS.escape(id)}"]`)
		const target =
			row?.querySelector<HTMLElement>('a[href]') ?? row?.querySelector<HTMLElement>('button, input')
		if (target) {
			target.focus({ preventScroll: true })
			return
		}
	}
}

/**
 * Shows one row of the content table: the table scrolls to it and outlines it for a few seconds,
 * through the layout's `highlightedItemId`. Showing a row clears the search and the filters, so
 * the row is never hidden.
 */
export function useRevealContentRow() {
	const highlightedItemId = ref<string>()
	let clearTimer: ReturnType<typeof setTimeout> | undefined

	async function reveal(id: string) {
		clearTimeout(clearTimer)
		highlightedItemId.value = undefined
		await nextTick()
		highlightedItemId.value = id
		clearTimer = setTimeout(() => {
			highlightedItemId.value = undefined
		}, HIGHLIGHT_MS)
		await focusRow(id)
	}

	onScopeDispose(() => clearTimeout(clearTimer))

	return { highlightedItemId, reveal }
}
