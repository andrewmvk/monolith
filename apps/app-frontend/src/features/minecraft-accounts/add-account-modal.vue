<template>
	<NewModal ref="modal" :header="formatMessage(messages.header)" max-width="480px">
		<div class="flex flex-col gap-4">
			<div class="flex flex-col gap-2">
				<Button size="lg" class="w-full" @click="choose('microsoft')">
					<LogInIcon aria-hidden="true" />
					{{ formatMessage(messages.microsoft) }}
				</Button>
				<p class="m-0 text-sm text-secondary">
					{{ formatMessage(messages.microsoftDescription) }}
				</p>
			</div>
			<div class="flex flex-col gap-2">
				<Button size="lg" class="w-full" @click="choose('offline')">
					<UserIcon aria-hidden="true" />
					{{ formatMessage(messages.offline) }}
				</Button>
				<p class="m-0 text-sm text-secondary">
					{{ formatMessage(messages.offlineDescription) }}
				</p>
			</div>
		</div>
	</NewModal>
</template>

<script setup lang="ts">
import { LogInIcon, UserIcon } from '@modrinth/assets'
import { Button, defineMessages, NewModal, useVIntl } from '@modrinth/ui'
import { ref } from 'vue'

import type { MinecraftAccountType } from '@/platform/app-lib/minecraft-accounts/types'

const emit = defineEmits<{
	choose: [accountType: MinecraftAccountType]
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	header: { id: 'minecraft-account.add.header', defaultMessage: 'Add account' },
	microsoft: { id: 'minecraft-account.add.microsoft', defaultMessage: 'Microsoft account' },
	microsoftDescription: {
		id: 'minecraft-account.add.microsoft-description',
		defaultMessage: 'Sign in with the Microsoft account that owns Minecraft.',
	},
	offline: { id: 'minecraft-account.offline-account', defaultMessage: 'Offline account' },
	offlineDescription: {
		id: 'minecraft-account.add.offline-description',
		defaultMessage: 'Pick a username and play without signing in.',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()

function show(event?: MouseEvent) {
	modal.value?.show(event)
}

function choose(accountType: MinecraftAccountType) {
	modal.value?.hide()
	emit('choose', accountType)
}

defineExpose({ show })
</script>
