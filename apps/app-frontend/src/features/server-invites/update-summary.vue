<template>
	<div class="flex flex-col gap-3 px-6 pt-4">
		<div class="flex min-w-0 items-center gap-2 text-sm text-secondary">
			<ServerIcon class="size-4 shrink-0" aria-hidden="true" />
			<span class="min-w-0 truncate font-semibold text-contrast">{{ serverName }}</span>
			<BulletDivider />
			<span class="shrink-0 font-mono tabular-nums">{{ revisionLabel }}</span>
		</div>
	</div>
</template>

<script setup lang="ts">
import { ServerIcon } from '@modrinth/assets'
import { BulletDivider, defineMessages, useVIntl } from '@modrinth/ui'
import { computed } from 'vue'

const props = defineProps<{
	serverName: string
	revision: number
	installedRevision?: number | null
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	revision: { id: 'server-invites.update.revision', defaultMessage: 'Revision {revision}' },
	revisionChange: {
		id: 'server-invites.update.revision-change',
		defaultMessage: 'Revision {from} → {to}',
	},
})

const revisionLabel = computed(() =>
	props.installedRevision
		? formatMessage(messages.revisionChange, { from: props.installedRevision, to: props.revision })
		: formatMessage(messages.revision, { revision: props.revision }),
)
</script>
