<template>
	<div
		v-tooltip="formatMessage(messages.copyTooltip)"
		class="flex min-w-0 flex-row items-center gap-2 truncate hover:cursor-pointer hover:underline"
		data-subdomain-label
		@click.stop.prevent="copyAddress"
	>
		<Separator v-if="!noSeparator" />

		<div class="flex flex-row items-center gap-1.5">
			<LinkIcon />
			<div class="flex min-w-0 font-medium text-sm text-nowrap">
				{{ address }}
			</div>
		</div>
	</div>
</template>

<script setup lang="ts">
import { LinkIcon } from '@modrinth/assets'

import { defineMessages, useVIntl } from '#ui/composables/i18n'
import { injectNotificationManager } from '#ui/providers'

import Separator from './Separator.vue'

const props = defineProps<{
	address: string
	noSeparator?: boolean
}>()

const { formatMessage } = useVIntl()
const { addNotification } = injectNotificationManager()

const messages = defineMessages({
	copyTooltip: {
		id: 'servers.labels.address.copy-tooltip',
		defaultMessage: 'Copy server address',
	},
	copiedTitle: {
		id: 'servers.labels.address.copied-title',
		defaultMessage: 'Server address copied',
	},
	copiedText: {
		id: 'servers.labels.address.copied-text',
		defaultMessage: "The server's address has been copied to your clipboard.",
	},
})

async function copyAddress() {
	await navigator.clipboard.writeText(props.address)
	addNotification({
		title: formatMessage(messages.copiedTitle),
		text: formatMessage(messages.copiedText),
		type: 'success',
	})
}
</script>
