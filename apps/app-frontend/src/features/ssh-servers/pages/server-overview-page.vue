<template>
	<div class="relative flex select-none flex-col gap-6">
		<ServerManageStats
			v-if="server && (statsAvailable || statsPending)"
			:key="server.id"
			:data="stats"
			:loading="!statsAvailable"
			:server-id="server.id"
			:storage-link="filesLink"
		/>
		<div
			v-else
			class="flex flex-col items-center gap-4 md:flex-row"
			style="font-variant-numeric: tabular-nums"
		>
			<ServerStatCard
				:title="formatMessage(messages.statusTitle)"
				:icon="PowerIcon"
				:value="statusValue"
				:secondary="latency"
			/>
			<ServerStatCard
				:title="formatMessage(messages.playersTitle)"
				:icon="UsersIcon"
				:value="playersValue"
				:secondary="playersMax"
			/>
			<ServerStatCard :title="formatMessage(messages.versionTitle)" :icon="VersionIcon">
				<template #value>
					<span
						class="line-clamp-2 break-words font-mono text-2xl font-semibold leading-tight tabular-nums"
					>
						{{ onlineText(status?.version) }}
					</span>
				</template>
			</ServerStatCard>
		</div>

		<div class="flex flex-1 flex-col">
			<span class="shrink-0 font-display text-lg font-semibold text-contrast">
				{{ formatMessage(showTerminal ? messages.terminalTitle : messages.consoleTitle) }}
			</span>

			<SshConnectionProblem
				v-if="problem && server"
				:server="server"
				:error="problem"
				:retrying="retrying"
				compact
				@retry="retry"
			/>
			<ConsolePageLayout v-else min-log-height="28rem" />
		</div>
	</div>
</template>

<script setup lang="ts">
import { PowerIcon, UsersIcon, VersionIcon } from '@modrinth/assets'
import {
	ConsolePageLayout,
	defineMessages,
	provideConsoleManager,
	ServerManageStats,
	ServerStatCard,
	useVIntl,
} from '@modrinth/ui'
import { computed, watch } from 'vue'

import { sendSshCommand } from '@/platform/app-lib/ssh-console/commands'

import { transitionMessages, useSshPowerTransition } from '../console/power-transition'
import { useSshEulaHint } from '../console/use-ssh-eula-hint'
import { useSshHostTerminal } from '../console/use-ssh-host-terminal'
import { useSshLogHistory } from '../console/use-ssh-log-history'
import { useSshLogTail } from '../console/use-ssh-log-tail'
import { useSshServerState } from '../console/use-ssh-server-state'
import { useSshServerStats } from '../console/use-ssh-server-stats'
import { describeSshError } from '../error-messages'
import SshConnectionProblem from '../files/connection-problem.vue'
import { useConnectionProblem } from '../use-connection-problem'
import { useSshCapabilities } from '../use-ssh-capabilities'
import { sshServerPath } from '../use-ssh-server-details'
import { injectSshServerPage } from './context'

const { formatMessage } = useVIntl()
const serverPage = injectSshServerPage()
const { server } = serverPage
const { status, phase, rconConfigured, canSendCommands, capabilitiesQuery, refreshCapabilities } =
	useSshServerState()
const { terminalAvailable } = useSshCapabilities(server)

const messages = defineMessages({
	statusTitle: {
		id: 'app.settings.synced-options.multiplayer-servers.status',
		defaultMessage: 'Status',
	},
	playersTitle: { id: 'app.ssh-servers.overview.players', defaultMessage: 'Players' },
	versionTitle: { id: 'app.java-detection.columns.version', defaultMessage: 'Version' },
	online: { id: 'project.server.status.online', defaultMessage: 'Online' },
	offline: { id: 'project.server.status.offline', defaultMessage: 'Offline' },
	latency: { id: 'app.ssh-servers.overview.latency', defaultMessage: '{ms} ms' },
	playersMax: { id: 'app.ssh-servers.overview.players-max', defaultMessage: '/ {max}' },
	consoleTitle: { id: 'app.ssh-servers.overview.console', defaultMessage: 'Console' },
	terminalTitle: { id: 'app.ssh-servers.overview.terminal', defaultMessage: 'Terminal' },
	rconOffTooltip: {
		id: 'app.ssh-servers.overview.rcon-off-tooltip',
		defaultMessage:
			"To send commands, set enable-rcon to true and choose an rcon.password in the server's properties, then restart the server. RCON stays inside the SSH connection, so its port does not need to be opened.",
	},
	serverOfflineTooltip: {
		id: 'app.ssh-servers.overview.server-offline-tooltip',
		defaultMessage: 'The server is offline, so it cannot take commands.',
	},
})

const { available: statsAvailable, pending: statsPending, stats } = useSshServerStats()
const filesLink = computed(() => (server.value ? `${sshServerPath(server.value.id)}/files` : null))

const tail = useSshLogTail({
	serverId: computed(() => server.value?.id ?? ''),
	modified: computed(() => server.value?.modified),
	enabled: computed(() => server.value !== undefined),
})
const { consoleState } = tail
const { links: eulaLinks } = useSshEulaHint({
	serverId: () => server.value?.id ?? '',
	lines: consoleState.output,
	addLines: consoleState.addLines,
})
const { loadHistory, links: historyLinks } = useSshLogHistory(() => server.value?.id ?? '')
const links = [...eulaLinks, ...historyLinks]

const emDash = '—'

function onlineText(value: string | null | undefined) {
	return status.value?.online && value ? value : emDash
}

const { transition } = useSshPowerTransition(() => server.value?.id ?? '')

const showTerminal = computed(
	() => terminalAvailable.value && phase.value === 'offline' && transition.value === undefined,
)
const hostTerminal = useSshHostTerminal(() => server.value?.id ?? '')

const statusValue = computed(() => {
	if (transition.value) return formatMessage(transitionMessages[transition.value.action])
	if (phase.value === 'starting') return formatMessage(transitionMessages.start)
	if (!status.value) return emDash
	return formatMessage(status.value.online ? messages.online : messages.offline)
})
const latency = computed(() =>
	status.value?.online && status.value.latency_ms !== null
		? formatMessage(messages.latency, { ms: status.value.latency_ms })
		: null,
)
const playersValue = computed(() =>
	status.value?.online && status.value.players_online !== null
		? String(status.value.players_online)
		: emDash,
)
const playersMax = computed(() =>
	status.value?.online && status.value.players_max !== null
		? formatMessage(messages.playersMax, { max: status.value.players_max })
		: null,
)

const { problem, report, clear } = useConnectionProblem()

watch(
	() => capabilitiesQuery.error.value,
	(error) => report(error),
	{ immediate: true },
)
watch([tail.state, tail.error], ([state, error]) => {
	if (state === 'failed' || state === 'reconnecting') report(error)
	else if (state === 'live') {
		clear()
		if (capabilitiesQuery.isError.value) void capabilitiesQuery.refetch()
	}
})
watch(
	() => capabilitiesQuery.dataUpdatedAt.value,
	() => {
		if (tail.state.value !== 'failed' && tail.state.value !== 'reconnecting') clear()
	},
)
watch(
	() => server.value?.id,
	() => clear(),
)

const retrying = computed(
	() => tail.state.value === 'connecting' || capabilitiesQuery.isFetching.value,
)

function retry() {
	void capabilitiesQuery.refetch()
	void tail.restart()
}

const commandInputTooltip = computed(() => {
	if (!capabilitiesQuery.isSuccess.value) return undefined
	if (!rconConfigured.value) return formatMessage(messages.rconOffTooltip)
	if (!canSendCommands.value) return formatMessage(messages.serverOfflineTooltip)
	return undefined
})

async function sendCommand(command: string) {
	const trimmed = command.trim()
	if (!trimmed || !server.value) return
	consoleState.addLegacyLog(`> ${trimmed}`)
	try {
		const output = await sendSshCommand(server.value.id, trimmed)
		if (output.trim()) consoleState.addLegacyLog(output)
	} catch (error) {
		consoleState.addLines([{ text: describeSshError(error, formatMessage), level: 'error' }])
		void refreshCapabilities()
	}
}

provideConsoleManager({
	logLines: consoleState.output,
	sendCommand: (command) => void sendCommand(command),
	showCommandInput: true,
	disableCommandInput: computed(() => !canSendCommands.value),
	disableCommandInputTooltip: commandInputTooltip,
	loading: computed(() => !showTerminal.value && tail.state.value === 'connecting'),
	hostTerminal: { active: showTerminal, ...hostTerminal, loadHistory },
	links,
	onClear: () => consoleState.clear(),
	hideShare: true,
	emptyStateType: 'self-hosted',
})
</script>
