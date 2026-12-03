<template>
	<div class="flex flex-col gap-6">
		<DetailsFields />

		<div class="flex flex-col gap-2.5">
			<h2 class="m-0 text-lg font-semibold text-contrast">
				{{ formatMessage(messages.deleteTitle) }}
			</h2>
			<Button
				type="colored"
				color="red"
				class="w-fit"
				:disabled="removing"
				@click="deleteModal?.show()"
			>
				<SpinnerIcon v-if="removing" class="animate-spin" aria-hidden="true" />
				<TrashIcon v-else aria-hidden="true" />
				{{ formatMessage(messages.deleteButton) }}
			</Button>
			<p class="m-0">{{ formatMessage(messages.deleteDescription) }}</p>
		</div>
	</div>
	<ConfirmModal
		ref="deleteModal"
		:title="formatMessage(messages.confirmTitle)"
		:description="
			formatMessage(messages.confirmDescription, { name: form.server.value?.name ?? '' })
		"
		:proceed-label="formatMessage(commonMessages.deleteLabel)"
		:markdown="false"
		danger
		@proceed="deleteServer"
	/>
</template>

<script setup lang="ts">
import { SpinnerIcon, TrashIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	ConfirmModal,
	defineMessages,
	injectServerSettings,
	useVIntl,
} from '@modrinth/ui'
import { ref } from 'vue'
import { useRouter } from 'vue-router'

import { useSshFailureNotifier } from '../error-messages'
import DetailsFields from '../fields/details-fields.vue'
import { injectSshServerForm } from '../server-form'
import { useSshServerMutations } from '../use-ssh-server-mutations'

const { formatMessage } = useVIntl()
const notifyFailure = useSshFailureNotifier()
const router = useRouter()
const form = injectSshServerForm()
const { closeModal } = injectServerSettings()
const { remove } = useSshServerMutations()

const messages = defineMessages({
	deleteTitle: { id: 'app.ssh-servers.settings.delete-title', defaultMessage: 'Delete server' },
	deleteButton: {
		id: 'app.ssh-servers.settings.delete-button',
		defaultMessage: 'Delete server',
	},
	deleteDescription: {
		id: 'app.ssh-servers.settings.delete-description',
		defaultMessage:
			'Removes this server and its saved login details from Monolith. Nothing on the server itself is changed.',
	},
	deleteFailed: {
		id: 'app.ssh-servers.settings.delete-failed',
		defaultMessage: 'Could not delete the server',
	},
	confirmTitle: {
		id: 'app.ssh-servers.settings.delete-confirm-title',
		defaultMessage: 'Delete server?',
	},
	confirmDescription: {
		id: 'app.ssh-servers.settings.delete-confirm-description',
		defaultMessage:
			'{name} will be removed from Monolith, along with its saved login details. Nothing on the server itself is changed.',
	},
})

const deleteModal = ref<InstanceType<typeof ConfirmModal>>()
const removing = ref(false)

async function deleteServer() {
	const saved = form.server.value
	if (!saved || removing.value) return
	removing.value = true
	try {
		await remove.mutateAsync(saved.id)
		closeModal?.()
		await router.replace('/hosting/manage')
	} catch (error) {
		notifyFailure(formatMessage(messages.deleteFailed), error)
	} finally {
		removing.value = false
	}
}
</script>
