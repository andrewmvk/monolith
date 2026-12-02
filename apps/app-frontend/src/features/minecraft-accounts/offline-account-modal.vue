<template>
	<NewModal ref="modal" :header="formatMessage(messages.header)" max-width="480px">
		<form class="flex flex-col gap-3 pb-1" @submit.prevent="submit">
			<p class="m-0 text-secondary">{{ formatMessage(messages.description) }}</p>
			<div class="flex flex-col gap-2">
				<label for="offline-account-name" class="font-semibold text-contrast">
					{{ formatMessage(messages.usernameLabel) }}
				</label>
				<Input
					id="offline-account-name"
					v-model="username"
					size="medium"
					name="username"
					autocomplete="off"
					:disabled="submitting"
					:error="Boolean(errorMessage)"
					:aria-describedby="errorMessage ? 'offline-account-name-error' : undefined"
				/>
				<p v-if="errorMessage" id="offline-account-name-error" class="m-0 text-sm text-red">
					{{ errorMessage }}
				</p>
			</div>
		</form>
		<template #actions>
			<div class="flex justify-end gap-2">
				<Button type="outlined" :disabled="submitting" @click="modal?.hide()">
					<XIcon aria-hidden="true" />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button type="colored" color="brand" :loading="submitting" @click="submit">
					<PlusIcon aria-hidden="true" />
					{{ formatMessage(messages.submit) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>

<script setup lang="ts">
import { PlusIcon, XIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	defineMessages,
	injectNotificationManager,
	Input,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { ref } from 'vue'

import { offlineLogin } from '@/platform/app-lib/minecraft-accounts/commands'
import type { MinecraftCredentials } from '@/platform/app-lib/minecraft-accounts/types'

const SUBMIT_COOLDOWN_MS = 1000
const OFFLINE_USERNAME_INVALID_CODE = 'offline_account_invalid_username'
const OFFLINE_USERNAME_PATTERN = /^[A-Za-z0-9_]{3,16}$/

const emit = defineEmits<{
	created: [credentials: MinecraftCredentials]
}>()

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()

const messages = defineMessages({
	header: {
		id: 'minecraft-account.offline.header',
		defaultMessage: 'Add offline account',
	},
	description: {
		id: 'minecraft-account.offline.description',
		defaultMessage: 'Choose a username for this account. It is only stored on this device.',
	},
	usernameLabel: {
		id: 'minecraft-account.offline.username-label',
		defaultMessage: 'Username',
	},
	usernameInvalid: {
		id: 'minecraft-account.offline.username-invalid',
		defaultMessage:
			'Usernames must be 3 to 16 characters long and can only contain letters, numbers, and underscores.',
	},
	submit: {
		id: 'minecraft-account.offline.submit',
		defaultMessage: 'Add account',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const username = ref('')
const errorMessage = ref<string>()
const submitting = ref(false)
let lastSubmitAt = 0

function show(event?: MouseEvent) {
	username.value = ''
	errorMessage.value = undefined
	modal.value?.show(event)
}

async function submit() {
	if (submitting.value || Date.now() - lastSubmitAt < SUBMIT_COOLDOWN_MS) return

	const name = username.value.trim()
	if (!OFFLINE_USERNAME_PATTERN.test(name)) {
		errorMessage.value = formatMessage(messages.usernameInvalid)
		return
	}

	errorMessage.value = undefined
	submitting.value = true
	lastSubmitAt = Date.now()

	try {
		const credentials = await offlineLogin(name)
		modal.value?.hide()
		emit('created', credentials)
	} catch (error) {
		if ((error as { code?: string } | undefined)?.code === OFFLINE_USERNAME_INVALID_CODE) {
			errorMessage.value = formatMessage(messages.usernameInvalid)
		} else {
			handleError(error as Error)
		}
	} finally {
		submitting.value = false
	}
}

defineExpose({
	show,
})
</script>
