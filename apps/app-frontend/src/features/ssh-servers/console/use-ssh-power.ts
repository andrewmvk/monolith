import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { computed, onBeforeUnmount, watch } from 'vue'

import { sendSshCommand } from '@/platform/app-lib/ssh-console/commands'
import {
	killSshServer,
	restartSshServer,
	startSshServer,
	stopSshServer,
} from '@/platform/app-lib/ssh-process/commands'

import { describeSshError, isSshCapabilityDenied } from '../error-messages'
import { injectSshServerPage } from '../pages/context'
import { refreshSshServerCapabilities } from '../queries'
import { useSshServerBusy } from '../use-operation-progress'
import { useSshCapabilities } from '../use-ssh-capabilities'
import { isTransitionSettled, type PowerAction, useSshPowerTransition } from './power-transition'
import { sshConsoleKeys } from './queries'
import { useSshServerState } from './use-ssh-server-state'

const POLL_MS = 3_000

const messages = defineMessages({
	startFailed: {
		id: 'app.ssh-servers.console.start-failed',
		defaultMessage: 'Failed to start the server',
	},
	stopFailed: {
		id: 'app.ssh-servers.console.stop-failed',
		defaultMessage: 'Failed to stop the server',
	},
	restartFailed: {
		id: 'app.ssh-servers.console.restart-failed',
		defaultMessage: 'Failed to restart the server',
	},
	stoppedEarly: {
		id: 'app.ssh-servers.console.stopped-early',
		defaultMessage: 'The server stopped while it was starting.',
	},
})

const failureMessages: Record<PowerAction, typeof messages.startFailed> = {
	start: messages.startFailed,
	stop: messages.stopFailed,
	restart: messages.restartFailed,
}

/**
 * Start, stop and restart of a self-hosted server. The action that runs is the power transition of
 * the server: it is set before the call and ends with the result of the call, or with the ping.
 */
export function useSshPower() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()
	const { server } = injectSshServerPage()
	const { phase, rconConfigured, status, statusQuery, processRunning } = useSshServerState({
		syncChanges: true,
	})
	const { commandsAvailable } = useSshCapabilities(server)
	const { transition, begin, clear } = useSshPowerTransition(() => server.value?.id ?? '')
	const serverBusy = useSshServerBusy(() => server.value?.id ?? '')

	let pollTimer: ReturnType<typeof setInterval> | undefined
	let seenRunning = false
	let calling = false

	const busy = computed(() => transition.value?.action ?? null)
	const idle = computed(() => busy.value === null)
	const online = computed(() => phase.value === 'online')

	const canStart = computed(
		() => commandsAvailable.value && phase.value === 'offline' && idle.value && !serverBusy.value,
	)
	const canRestart = computed(
		() => commandsAvailable.value && online.value && idle.value && !serverBusy.value,
	)
	const canStop = computed(() => {
		if (!idle.value) return false
		if (commandsAvailable.value) return phase.value === 'online' || phase.value === 'starting'
		return rconConfigured.value && online.value
	})

	function refreshProcess() {
		const id = server.value?.id
		if (id) void queryClient.invalidateQueries({ queryKey: sshConsoleKeys.process(id) })
	}

	function settle() {
		const current = transition.value
		if (current && isTransitionSettled(current, status.value?.online)) clear()
	}

	function stopPolling() {
		clearInterval(pollTimer)
		pollTimer = undefined
	}

	watch(
		transition,
		(current) => {
			stopPolling()
			if (!current) return
			pollTimer = setInterval(() => {
				void statusQuery.refetch()
				settle()
			}, POLL_MS)
		},
		{ immediate: true },
	)
	watch(status, settle)
	onBeforeUnmount(stopPolling)

	watch(processRunning, (running) => {
		if (transition.value?.action !== 'start') return
		if (running) seenRunning = true
		else if (seenRunning && running === false && !calling) {
			clear()
			addNotification({
				type: 'error',
				title: formatMessage(messages.startFailed),
				text: formatMessage(messages.stoppedEarly),
			})
			refreshProcess()
		}
	})

	/** Returns whether the server is still running after a stop, so that a force stop is offered. */
	async function perform(id: string, action: PowerAction): Promise<boolean> {
		if (action === 'start') {
			await startSshServer(id)
			return false
		}
		if (!commandsAvailable.value) {
			await sendSshCommand(id, 'stop')
			return false
		}
		if (action === 'stop') return (await stopSshServer(id)) === 'still_running'
		return (await restartSshServer(id)).outcome === 'still_running'
	}

	/** Runs `action`. Resolves to `true` when the server did not stop and can be force stopped. */
	async function run(action: PowerAction): Promise<boolean> {
		const id = server.value?.id
		if (!id || !idle.value) return false
		begin(action)
		calling = true
		seenRunning = false
		let stillRunning = false
		try {
			stillRunning = await perform(id, action)
			if (stillRunning || action === 'restart') clear()
		} catch (error) {
			if (transition.value?.action === action) {
				clear()
				if (isSshCapabilityDenied(error)) void refreshSshServerCapabilities(queryClient, id)
				addNotification({
					type: 'error',
					title: formatMessage(failureMessages[action]),
					text: describeSshError(error, formatMessage),
				})
			}
		} finally {
			calling = false
			refreshProcess()
			void statusQuery.refetch()
		}
		return stillRunning
	}

	async function forceKill() {
		const id = server.value?.id
		if (!id) return
		begin('stop')
		try {
			if ((await killSshServer(id)) === 'still_running') clear()
		} catch (error) {
			clear()
			if (isSshCapabilityDenied(error)) void refreshSshServerCapabilities(queryClient, id)
			addNotification({
				type: 'error',
				title: formatMessage(messages.stopFailed),
				text: describeSshError(error, formatMessage),
			})
		} finally {
			refreshProcess()
			void statusQuery.refetch()
		}
	}

	return {
		busy,
		canStart,
		canRestart,
		canStop,
		commandsAvailable,
		run,
		forceKill,
	}
}
