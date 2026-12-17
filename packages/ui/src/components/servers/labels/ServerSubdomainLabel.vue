<template>
	<div
		v-if="text && (address || !isHidden)"
		v-tooltip="address ? formatMessage(messages.copyTooltip) : 'Copy custom URL'"
		class="flex min-w-0 flex-row items-center gap-2 truncate hover:cursor-pointer hover:underline"
		data-subdomain-label
		@click.stop.prevent="address ? copyAddress() : undefined"
	>
		<Separator v-if="!noSeparator" />

		<div class="flex flex-row items-center gap-1.5">
			<LinkIcon />
			<div
				class="flex min-w-0 font-mono font-medium text-sm text-nowrap"
				:class="subdomain ? 'hover:underline' : ''"
				@click="subdomain ? copySubdomain() : undefined"
			>
				{{ text }}
			</div>
		</div>
	</div>
</template>

<script setup lang="ts">
import { LinkIcon } from '@modrinth/assets'
import { injectNotificationManager } from '@modrinth/ui'
import { computed } from 'vue'
import { useRoute } from 'vue-router'

import { defineMessages, useVIntl } from '#ui/composables/i18n'
import { useServerPreferences } from '#ui/composables/server-preferences'

import Separator from './Separator.vue'

const { addNotification } = injectNotificationManager()
const { formatMessage } = useVIntl()

/**
 * A copyable link to a server: its `modrinth.gg` subdomain, which the user can hide, or with
 * `address`, the full address players join with, which is always shown.
 */
const props = defineProps<{
	subdomain?: string
	address?: string
	serverId?: string
	noSeparator?: boolean
}>()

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

const text = computed(
	() => props.address ?? (props.subdomain ? `${props.subdomain}.modrinth.gg` : ''),
)

const copySubdomain = () => {
	navigator.clipboard.writeText(text.value)
	addNotification({
		title: 'Custom URL copied',
		text: "Your server's URL has been copied to your clipboard.",
		type: 'success',
	})
}

async function copyAddress() {
	await navigator.clipboard.writeText(text.value)
	addNotification({
		title: formatMessage(messages.copiedTitle),
		text: formatMessage(messages.copiedText),
		type: 'success',
	})
}

const route = useRoute()
const serverId = props.serverId || (route.params.id as string)

const userPreferences = useServerPreferences(serverId)

const isHidden = computed(() => userPreferences.value.hideSubdomainLabel)
</script>
