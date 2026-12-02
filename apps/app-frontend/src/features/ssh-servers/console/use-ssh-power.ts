import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { computed, onBeforeUnmount, ref, watch } from 'vue'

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
import { useSshCapabilities } from '../use-ssh-capabilities'
import { isTransitionSettled, type PowerAction, useSshPowerTransition } from './power-transition'
import { sshConsoleKeys } from './queries'
import { linesSince, recentLog } from './recent-log'
import { findStartFailure } from './start-failure'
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

	const pending = ref<PowerAction | null>(null)
	const forcing = ref(false)
	const forceKillOffered = ref(false)
	let pollTimer: ReturnType<typeof setInterval> | undefined
	let logMark = 0
	let seenRunning = false
	let startCancelled = false

	const busy = computed(() =>
		forcing.value ? 'stop' : (pending.value ?? transition.value?.action ?? null),
	)
	const idle = computed(() => busy.value === null)
	const online = computed(() => phase.value === 'online')

	const canStart = computed(
		() => commandsAvailable.value && phase.value === 'offline' && idle.value,
	)
	const canRestart = computed(() => commandsAvailable.value && online.value && idle.value)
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
		if (current && isTransitionSettled(current, status.value?.online, Date.now())) clear()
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

	function failStart(line: string | null) {
		const id = server.value?.id
		if (!id || pending.value !== null || forcing.value) return
		if (transition.value?.action !== 'start') return
		clear()
		addNotification({
			type: 'error',
			title: formatMessage(messages.startFailed),
			text: line ?? formatMessage(messages.stoppedEarly),
		})
		refreshProcess()
	}

	function checkStart() {
		const id = server.value?.id
		if (!id || transition.value?.action !== 'start' || pending.value !== null) return
		const failure = findStartFailure(linesSince(id, logMark))
		if (failure) failStart(failure)
	}

	watch(() => recentLog(server.value?.id ?? '').total, checkStart)
	watch(pending, checkStart)
	watch(processRunning, (running) => {
		if (transition.value?.action !== 'start') return
		if (running) seenRunning = true
		else if (seenRunning && running === false) {
			const id = server.value?.id
			failStart(id ? findStartFailure(linesSince(id, logMark)) : null)
		}
	})

	async function perform(id: string, action: PowerAction) {
		if (action === 'start') {
			await startSshServer(id)
			return
		}
		if (!commandsAvailable.value) {
			await sendSshCommand(id, 'stop')
			return
		}
		if (action === 'stop') {
			const outcome = await stopSshServer(id)
			if (outcome === 'still_running') {
				clear()
				forceKillOffered.value = true
			}
			return
		}
		const outcome = await restartSshServer(id)
		if (outcome.outcome === 'still_running') {
			clear()
			forceKillOffered.value = true
		}
	}

	async function run(action: PowerAction) {
		const id = server.value?.id
		if (!id || pending.value) return
		pending.value = action
		logMark = recentLog(id).total
		seenRunning = false
		startCancelled = false
		begin(action)
		try {
			await perform(id, action)
		} catch (error) {
			if (!startCancelled) {
				clear()
				if (isSshCapabilityDenied(error)) void refreshSshServerCapabilities(queryClient, id)
				addNotification({
					type: 'error',
					title: formatMessage(failureMessages[action]),
					text: describeSshError(error, formatMessage),
				})
			}
		} finally {
			pending.value = null
			refreshProcess()
			void statusQuery.refetch()
		}
	}

	async function forceKill() {
		const id = server.value?.id
		if (!id || forcing.value) return
		if (busy.value === 'start') startCancelled = true
		forcing.value = true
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
			forcing.value = false
			refreshProcess()
			void statusQuery.refetch()
		}
	}

	return {
		busy,
		forceKillOffered,
		canStart,
		canRestart,
		canStop,
		commandsAvailable,
		run,
		forceKill,
	}
}
