import { nextTick, shallowRef } from 'vue'

/**
 * One question that the caller can wait for, shown by a confirm dialog of the caller's choice.
 * Asking a new question answers a pending one with `false`. A modal reports hiding before or after
 * `proceed`, so `decline` waits a tick and only answers `false` when `accept` did not come.
 */
export function createConfirmation<T>(initial: T) {
	const content = shallowRef<T>(initial)
	let resolveAnswer: ((confirmed: boolean) => void) | null = null
	let accepted = false

	function settle(confirmed: boolean) {
		const resolve = resolveAnswer
		resolveAnswer = null
		resolve?.(confirmed)
	}

	function ask(next: T) {
		settle(false)
		content.value = next
		accepted = false
		return new Promise<boolean>((resolve) => {
			resolveAnswer = resolve
		})
	}

	function accept() {
		accepted = true
		settle(true)
	}

	function decline() {
		void nextTick(() => {
			if (!accepted) settle(false)
		})
	}

	return { content, ask, accept, decline }
}
