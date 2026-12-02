import { defineMessages } from '@modrinth/ui'
import { computed, type MaybeRefOrGetter, ref, toValue } from 'vue'

export type PowerAction = 'start' | 'stop' | 'restart'

const TRANSITION_MS = 120_000
const RESTART_SETTLE_MS = 8_000

export const powerMessages = defineMessages({
	starting: { id: 'app.ssh-servers.console.starting', defaultMessage: 'Starting' },
	stopping: { id: 'app.ssh-servers.console.stopping', defaultMessage: 'Stopping' },
	restarting: { id: 'app.ssh-servers.console.restarting', defaultMessage: 'Restarting' },
})

export const transitionMessages = {
	start: powerMessages.starting,
	stop: powerMessages.stopping,
	restart: powerMessages.restarting,
}

interface PowerTransition {
	action: PowerAction
	startedAt: number
}

const transitions = ref<Record<string, PowerTransition>>({})
const expiries = new Map<string, ReturnType<typeof setTimeout>>()

export function isTransitionSettled(
	transition: PowerTransition,
	online: boolean | undefined,
	now: number,
) {
	if (online === undefined) return false
	switch (transition.action) {
		case 'start':
			return online
		case 'stop':
			return !online
		case 'restart':
			return online && now - transition.startedAt >= RESTART_SETTLE_MS
	}
}

export function useSshPowerTransition(serverId: MaybeRefOrGetter<string>) {
	const transition = computed(() => transitions.value[toValue(serverId)])

	function clear() {
		const id = toValue(serverId)
		clearTimeout(expiries.get(id))
		expiries.delete(id)
		const { [id]: _ended, ...rest } = transitions.value
		transitions.value = rest
	}

	function begin(action: PowerAction) {
		const id = toValue(serverId)
		clearTimeout(expiries.get(id))
		transitions.value = { ...transitions.value, [id]: { action, startedAt: Date.now() } }
		expiries.set(id, setTimeout(clear, TRANSITION_MS))
	}

	return { transition, begin, clear }
}
