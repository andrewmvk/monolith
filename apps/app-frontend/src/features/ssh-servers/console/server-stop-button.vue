<template>
	<template v-if="canStop || stopping">
		<Button
			v-tooltip="formatMessage(messages.tooltip)"
			type="colored"
			color="red"
			size="xl"
			:disabled="stopping"
			@click="confirmModal?.show()"
		>
			<SpinnerIcon v-if="stopping" class="animate-spin" aria-hidden="true" />
			<StopCircleIcon v-else aria-hidden="true" />
			{{ formatMessage(stopping ? messages.stopping : commonMessages.stopButton) }}
		</Button>
		<ConfirmModal
			ref="confirmModal"
			:title="formatMessage(messages.confirmTitle)"
			:description="formatMessage(messages.confirmDescription, { name: serverName })"
			:proceed-label="formatMessage(commonMessages.stopButton)"
			:proceed-icon="StopCircleIcon"
			:markdown="false"
			@proceed="stop"
		/>
	</template>
</template>

<script setup lang="ts">
import { SpinnerIcon, StopCircleIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	ConfirmModal,
	defineMessages,
	injectNotificationManager,
	useVIntl,
} from '@modrinth/ui'
import { computed, onBeforeUnmount, ref, watch } from 'vue'

import { sendSshCommand } from '@/platform/app-lib/ssh-console/commands'

import { describeSshError } from '../error-messages'
import { injectSshServerPage } from '../pages/context'
import { useSshServerState } from './use-ssh-server-state'

const STOP_WAIT_MS = 60_000

const { formatMessage } = useVIntl()
const { addNotification } = injectNotificationManager()
const { server } = injectSshServerPage()
const { canStop, isOnline, statusQuery } = useSshServerState({ syncChanges: true })

const messages = defineMessages({
	stopping: { id: 'app.ssh-servers.console.stopping', defaultMessage: 'Stopping' },
	tooltip: {
		id: 'app.ssh-servers.console.stop-tooltip',
		defaultMessage:
			'Stops the server with the RCON stop command. Monolith cannot start it again: use your host to do that.',
	},
	confirmTitle: {
		id: 'app.ssh-servers.console.stop-confirm-title',
		defaultMessage: 'Stop the server?',
	},
	confirmDescription: {
		id: 'app.ssh-servers.console.stop-confirm-description',
		defaultMessage:
			'{name} will save its world and shut down, and players will be disconnected. Monolith cannot start servers: you will need to start it again from your host.',
	},
	failedTitle: {
		id: 'app.ssh-servers.console.stop-failed',
		defaultMessage: 'Failed to stop the server',
	},
})

const confirmModal = ref<InstanceType<typeof ConfirmModal>>()
const serverName = computed(() => server.value?.name ?? '')
const stopping = ref(false)
let stoppingTimeout: ReturnType<typeof setTimeout> | undefined

function finishStopping() {
	stopping.value = false
	clearTimeout(stoppingTimeout)
}

watch(isOnline, (online) => {
	if (!online && stopping.value) finishStopping()
})

onBeforeUnmount(() => clearTimeout(stoppingTimeout))

async function stop() {
	const id = server.value?.id
	if (!id || stopping.value) return
	stopping.value = true
	try {
		await sendSshCommand(id, 'stop')
		stoppingTimeout = setTimeout(finishStopping, STOP_WAIT_MS)
		void statusQuery.refetch()
	} catch (error) {
		finishStopping()
		addNotification({
			type: 'error',
			title: formatMessage(messages.failedTitle),
			text: describeSshError(error, formatMessage),
		})
	}
}
</script>
