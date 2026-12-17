<template>
	<ConfirmModal
		ref="modal"
		:title="formatMessage(messages.title)"
		:description="formatMessage(messages.description, { count })"
		:markdown="false"
		:proceed-label="formatMessage(messages.proceed)"
		:proceed-icon="DownloadIcon"
		:on-hide="handleHide"
		@proceed="handleProceed"
	/>
</template>

<script setup lang="ts">
import { DownloadIcon } from '@modrinth/assets'
import { ConfirmModal, defineMessages, useVIntl } from '@modrinth/ui'
import { nextTick, ref } from 'vue'

defineProps<{
	count: number
}>()

const emit = defineEmits<{
	proceed: []
	dismiss: []
}>()

const { formatMessage } = useVIntl()
const modal = ref<InstanceType<typeof ConfirmModal>>()
const proceeded = ref(false)

const messages = defineMessages({
	title: {
		id: 'server-invites.config.replace.title',
		defaultMessage: 'Replace your edited files?',
	},
	description: {
		id: 'server-invites.config.replace.description',
		defaultMessage:
			"Your version of {count, plural, one {# file} other {# files}} will be replaced with the owner's. This cannot be undone.",
	},
	proceed: { id: 'server-invites.config.replace.proceed', defaultMessage: 'Replace files' },
})

function show() {
	proceeded.value = false
	modal.value?.show()
}

function handleProceed() {
	proceeded.value = true
	emit('proceed')
}

function handleHide() {
	void nextTick(() => {
		if (!proceeded.value) emit('dismiss')
	})
}

defineExpose({ show })
</script>
