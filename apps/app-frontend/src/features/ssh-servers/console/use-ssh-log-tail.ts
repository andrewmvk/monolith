import { createConsoleState } from '@modrinth/ui'
import { onScopeDispose, type Ref, ref, shallowRef, watch } from 'vue'

import { startSshLogTail, stopSshLogTail } from '@/platform/app-lib/ssh-console/commands'
import type { SshEventError, SshLogTailEvent } from '@/platform/app-lib/ssh-console/types'

import { toSshEventError } from '../error-messages'
import { pushRecentLog } from './recent-log'

type SshLogTailState = 'connecting' | 'live' | 'missing' | 'reconnecting' | 'failed'

/**
 * Follows a server's log into a console buffer for as long as the calling scope lives. The tail
 * restarts when the server's saved details change, since that ends the session it was using.
 */
export function useSshLogTail(options: {
	serverId: Ref<string>
	/** Changes whenever the server is edited. */
	modified: Ref<string | undefined>
	enabled: Ref<boolean>
}) {
	const consoleState = createConsoleState()
	const state = ref<SshLogTailState>('connecting')
	const error = shallowRef<SshEventError | null>(null)
	let generation = 0

	function handle(mine: number, event: SshLogTailEvent) {
		if (mine !== generation) return
		switch (event.type) {
			case 'live':
				state.value = 'live'
				error.value = null
				break
			case 'lines':
				if (event.reset) consoleState.clear()
				pushRecentLog(options.serverId.value, event.lines, event.reset)
				if (event.lines.length > 0) consoleState.addLegacyLog(event.lines.join('\n'))
				if (state.value !== 'failed') state.value = 'live'
				break
			case 'missing':
				consoleState.clear()
				pushRecentLog(options.serverId.value, [], true)
				state.value = 'missing'
				break
			case 'reconnecting':
				state.value = 'reconnecting'
				error.value = event.error
				break
			case 'failed':
				state.value = 'failed'
				error.value = event.error
				break
		}
	}

	async function start() {
		const mine = ++generation
		const id = options.serverId.value
		error.value = null
		if (!id || !options.enabled.value) return
		state.value = 'connecting'
		try {
			await startSshLogTail(id, (event) => handle(mine, event))
		} catch (cause) {
			if (mine !== generation) return
			state.value = 'failed'
			error.value = toSshEventError(cause)
		}
	}

	function stop(id: string) {
		generation++
		if (id) void stopSshLogTail(id).catch(() => {})
	}

	watch(
		[options.serverId, options.modified, options.enabled],
		([id], previous) => {
			const previousId = previous?.[0]
			if (previousId && previousId !== id) stop(previousId)
			void start()
		},
		{ immediate: true },
	)

	onScopeDispose(() => stop(options.serverId.value))

	return { consoleState, state, error, restart: start }
}
