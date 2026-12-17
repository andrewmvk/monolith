import { getCurrentScope, onScopeDispose, readonly, ref } from 'vue'

const shiftHeld = ref(false)
let subscribers = 0

function updateFromEvent(event: KeyboardEvent) {
	if (shiftHeld.value !== event.shiftKey) shiftHeld.value = event.shiftKey
}

function clear() {
	shiftHeld.value = false
}

function subscribe() {
	if (typeof window === 'undefined') return
	if (subscribers++ > 0) return
	window.addEventListener('keydown', updateFromEvent, { passive: true })
	window.addEventListener('keyup', updateFromEvent, { passive: true })
	window.addEventListener('blur', clear)
}

function unsubscribe() {
	if (typeof window === 'undefined') return
	if (--subscribers > 0) return
	window.removeEventListener('keydown', updateFromEvent)
	window.removeEventListener('keyup', updateFromEvent)
	window.removeEventListener('blur', clear)
	shiftHeld.value = false
}

/**
 * Whether Shift is held. Every caller shares one set of window listeners, so a long list of rows
 * that each want to know does not add a listener per row.
 */
export function useShiftHeld() {
	subscribe()
	if (getCurrentScope()) onScopeDispose(unsubscribe)
	return readonly(shiftHeld)
}
