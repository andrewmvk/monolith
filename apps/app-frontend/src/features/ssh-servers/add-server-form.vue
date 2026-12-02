<template>
	<div class="flex min-h-0 flex-1 flex-col">
		<form
			class="flex min-h-0 max-h-[60vh] flex-col gap-6 overflow-y-auto px-6 py-1"
			@submit.prevent="save"
		>
			<DetailsFields />
			<ConnectionFields />
		</form>
		<div class="flex shrink-0 justify-end gap-2 p-4 pt-5">
			<Button :disabled="form.submitting.value" @click="emit('cancel')">
				<XIcon aria-hidden="true" />
				{{ formatMessage(commonMessages.cancelButton) }}
			</Button>
			<Button type="colored" color="brand" :loading="form.submitting.value" @click="save">
				<PlusIcon aria-hidden="true" />
				{{ formatMessage(messages.addServer) }}
			</Button>
		</div>
	</div>
</template>

<script setup lang="ts">
import { PlusIcon, XIcon } from '@modrinth/assets'
import { Button, commonMessages, defineMessages, useVIntl } from '@modrinth/ui'
import { watch } from 'vue'

import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import ConnectionFields from './fields/connection-fields.vue'
import DetailsFields from './fields/details-fields.vue'
import { provideSshServerForm, useSshServerForm } from './server-form'

const emit = defineEmits<{
	saved: [server: SshServer]
	cancel: []
	/** Whether a save is running, so the modal around the form can stay open until it finishes. */
	busy: [busy: boolean]
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	addServer: { id: 'app.ssh-servers.add-form.add-server', defaultMessage: 'Add server' },
})

const form = useSshServerForm(undefined)
provideSshServerForm(form)

watch(form.submitting, (submitting) => emit('busy', submitting), { flush: 'sync' })

async function save() {
	const saved = await form.submit()
	if (saved) emit('saved', saved)
}
</script>
