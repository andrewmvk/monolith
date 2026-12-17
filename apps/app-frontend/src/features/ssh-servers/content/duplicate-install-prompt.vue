<template>
	<ConfirmModal
		ref="modal"
		:title="formatMessage(messages.title)"
		:description="formatMessage(messages.description, { items })"
		:proceed-label="formatMessage(messages.proceed)"
		:proceed-icon="PlusIcon"
		:danger="false"
		:markdown="false"
		:on-hide="decline"
		@proceed="accept"
	/>
</template>

<script setup lang="ts">
import { PlusIcon } from '@modrinth/assets'
import { ConfirmModal, defineMessages, useVIntl } from '@modrinth/ui'
import { useTemplateRef, watch } from 'vue'

import { duplicateInstall } from './duplicate-install'

const { formatMessage } = useVIntl()
const { items, asked, accept, decline } = duplicateInstall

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

watch(asked, () => modal.value?.show())
</script>
