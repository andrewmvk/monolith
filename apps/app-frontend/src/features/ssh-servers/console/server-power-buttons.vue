<template>
	<template v-if="busy === 'start'">
		<Button type="colored" color="brand" size="xl" class="group" @click="cancelStartModal?.show()">
			<SpinnerIcon class="animate-spin" aria-hidden="true" />
			<span class="group-hover:hidden">{{ formatMessage(powerMessages.starting) }}</span>
			<span class="hidden group-hover:inline">{{
				formatMessage(commonMessages.cancelButton)
			}}</span>
		</Button>
	</template>
	<template v-else-if="busy === 'restart'">
		<Button type="colored" color="orange" size="xl" disabled>
			<SpinnerIcon class="animate-spin" aria-hidden="true" />
			{{ formatMessage(powerMessages.restarting) }}
		</Button>
	</template>
	<template v-else>
		<Button v-if="canStart" type="colored" color="brand" size="xl" @click="run('start')">
			<PlayIcon aria-hidden="true" />
			{{ formatMessage(messages.start) }}
		</Button>
		<Button
			v-if="canRestart"
			type="colored"
			color="orange"
			size="xl"
			@click="askConfirmation('restart')"
		>
			<UpdatedIcon aria-hidden="true" />
			{{ formatMessage(messages.restart) }}
		</Button>
		<Button
			v-if="canStop || busy === 'stop'"
			v-tooltip="formatMessage(commandsAvailable ? messages.stopTooltip : messages.stopRconTooltip)"
			type="colored"
			color="red"
			size="xl"
			class="group"
			@click="busy === 'stop' ? killModal?.show() : askConfirmation('stop')"
		>
			<SpinnerIcon v-if="busy === 'stop'" class="animate-spin" aria-hidden="true" />
			<StopCircleIcon v-else aria-hidden="true" />
			<template v-if="busy === 'stop'">
				<span class="group-hover:hidden">{{ formatMessage(powerMessages.stopping) }}</span>
				<span class="hidden group-hover:inline">{{ formatMessage(messages.killProceed) }}</span>
			</template>
			<template v-else>{{ formatMessage(commonMessages.stopButton) }}</template>
		</Button>
	</template>
	<ConfirmModal
		ref="confirmModal"
		:title="formatMessage(confirming === 'restart' ? messages.restartTitle : messages.stopTitle)"
		:description="
			formatMessage(confirming === 'restart' ? messages.restartDescription : stopDescription, {
				name: serverName,
			})
		"
		:proceed-label="
			formatMessage(confirming === 'restart' ? messages.restart : commonMessages.stopButton)
		"
		:proceed-icon="confirming === 'restart' ? UpdatedIcon : StopCircleIcon"
		:markdown="false"
		@proceed="proceed"
	/>
	<ConfirmModal
		ref="cancelStartModal"
		:title="formatMessage(messages.cancelStartTitle)"
		:description="formatMessage(messages.cancelStartDescription, { name: serverName })"
		:proceed-label="formatMessage(messages.killProceed)"
		:markdown="false"
		danger
		@proceed="forceKill"
	/>
	<ConfirmModal
		ref="killModal"
		:title="formatMessage(messages.killTitle)"
		:description="formatMessage(messages.killDescription, { name: serverName })"
		:proceed-label="formatMessage(messages.killProceed)"
		:markdown="false"
		danger
		@proceed="forceKill"
	/>
</template>

<script setup lang="ts">
import { PlayIcon, SpinnerIcon, StopCircleIcon, UpdatedIcon } from '@modrinth/assets'
import { Button, commonMessages, ConfirmModal, defineMessages, useVIntl } from '@modrinth/ui'
import { computed, ref, watch } from 'vue'

import { injectSshServerPage } from '../pages/context'
import { powerMessages } from './power-transition'
import { useSshPower } from './use-ssh-power'

const { formatMessage } = useVIntl()
const { server } = injectSshServerPage()
const { busy, forceKillOffered, canStart, canRestart, canStop, commandsAvailable, run, forceKill } =
	useSshPower()

const messages = defineMessages({
	start: { id: 'app.ssh-servers.console.start', defaultMessage: 'Start' },
	restart: { id: 'app.ssh-servers.console.restart', defaultMessage: 'Restart' },
	stopTooltip: {
		id: 'app.ssh-servers.console.stop-tooltip',
		defaultMessage: 'Stops the server with the RCON stop command, or by signalling its process.',
	},
	stopRconTooltip: {
		id: 'app.ssh-servers.console.stop-rcon-tooltip',
		defaultMessage:
			'Stops the server with the RCON stop command. Monolith cannot start it again: use your host to do that.',
	},
	stopTitle: {
		id: 'app.ssh-servers.console.stop-confirm-title',
		defaultMessage: 'Stop the server?',
	},
	stopDescription: {
		id: 'app.ssh-servers.console.stop-confirm-description',
		defaultMessage:
			'{name} will save its world and shut down, and players will be disconnected. Monolith cannot start servers: you will need to start it again from your host.',
	},
	stopDescriptionRestartable: {
		id: 'app.ssh-servers.console.stop-confirm-description-restartable',
		defaultMessage: '{name} will save its world and shut down, and players will be disconnected.',
	},
	restartTitle: {
		id: 'app.ssh-servers.console.restart-confirm-title',
		defaultMessage: 'Restart the server?',
	},
	restartDescription: {
		id: 'app.ssh-servers.console.restart-confirm-description',
		defaultMessage: '{name} will be restarted, and players will be disconnected.',
	},
	killTitle: {
		id: 'app.ssh-servers.console.kill-title',
		defaultMessage: 'Force stop the server?',
	},
	killDescription: {
		id: 'app.ssh-servers.console.kill-description',
		defaultMessage:
			'{name} did not stop in time. Force stopping ends it at once, and the latest changes to the world can be lost.',
	},
	killProceed: { id: 'app.ssh-servers.console.kill-proceed', defaultMessage: 'Force stop' },
	cancelStartTitle: {
		id: 'app.ssh-servers.console.cancel-start-title',
		defaultMessage: 'Cancel the start?',
	},
	cancelStartDescription: {
		id: 'app.ssh-servers.console.cancel-start-description',
		defaultMessage:
			'{name} is still starting. Cancelling force stops it, and the latest changes to the world can be lost.',
	},
})

const confirmModal = ref<InstanceType<typeof ConfirmModal>>()
const killModal = ref<InstanceType<typeof ConfirmModal>>()
const cancelStartModal = ref<InstanceType<typeof ConfirmModal>>()
const confirming = ref<'stop' | 'restart'>('stop')
const serverName = computed(() => server.value?.name ?? '')
const stopDescription = computed(() =>
	commandsAvailable.value ? messages.stopDescriptionRestartable : messages.stopDescription,
)

watch(forceKillOffered, (offered) => {
	if (!offered) return
	forceKillOffered.value = false
	killModal.value?.show()
})

function askConfirmation(action: 'stop' | 'restart') {
	confirming.value = action
	confirmModal.value?.show()
}

function proceed() {
	void run(confirming.value)
}
</script>
