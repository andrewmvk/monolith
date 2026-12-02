<template>
	<ConfirmModal
		ref="modal"
		:title="formatMessage(messages.title)"
		:description="formatMessage(messages.description, { items: pending?.items ?? '' })"
		:proceed-label="formatMessage(messages.proceed)"
		:proceed-icon="PlusIcon"
		:danger="false"
		:markdown="false"
		:on-hide="onHide"
		@proceed="accept"
	/>
</template>

<script setup lang="ts">
import { PlusIcon } from '@modrinth/assets'
import { ConfirmModal, defineMessages, useVIntl } from '@modrinth/ui'
import { nextTick, useTemplateRef, watch } from 'vue'

import { pendingDuplicateInstall as pending } from './duplicate-install'

const { formatMessage } = useVIntl()

const messages = defineMessages({
	title: {
		id: 'app.ssh-servers.content.duplicate.title',
		defaultMessage: 'Already installed?',
	},
	description: {
		id: 'app.ssh-servers.content.duplicate.description',
		defaultMessage: 'This looks already installed: {items}. Install it anyway?',
	},
	proceed: {
		id: 'app.ssh-servers.content.duplicate.proceed',
		defaultMessage: 'Install anyway',
	},
})

const modal = useTemplateRef<InstanceType<typeof ConfirmModal>>('modal')
let accepted = false

watch(pending, (value) => {
	if (!value) return
	accepted = false
	void nextTick(() => modal.value?.show())
})

function accept() {
	accepted = true
	pending.value?.resolve(true)
	pending.value = null
}

/** The modal reports hiding before or after `proceed`, so the decision waits for both. */
function onHide() {
	void nextTick(() => {
		if (accepted || !pending.value) return
		pending.value.resolve(false)
		pending.value = null
	})
}
</script>
