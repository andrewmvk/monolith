<template>
	<div class="flex flex-col gap-3 px-6 pt-4">
		<div class="flex min-w-0 items-center gap-2 text-sm text-secondary">
			<ServerIcon class="size-4 shrink-0" aria-hidden="true" />
			<span class="min-w-0 truncate font-semibold text-contrast">{{ serverName }}</span>
			<BulletDivider />
			<span class="shrink-0">{{ revisionLabel }}</span>
		</div>

		<div
			v-if="changelog"
			class="flex flex-col gap-1 rounded-xl border border-solid border-surface-5 bg-surface-2 p-3"
		>
			<span class="text-xs font-semibold text-secondary">
				{{ formatMessage(messages.ownerNote) }}
			</span>
			<p class="m-0 max-h-24 overflow-y-auto whitespace-pre-line text-sm text-primary">
				{{ changelog }}
			</p>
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
	changelog?: string | null
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	revision: { id: 'server-invites.update.revision', defaultMessage: 'Revision {revision}' },
	revisionChange: {
		id: 'server-invites.update.revision-change',
		defaultMessage: 'Revision {from} → {to}',
	},
	ownerNote: { id: 'server-invites.update.owner-note', defaultMessage: 'Note from the owner' },
})

const revisionLabel = computed(() =>
	props.installedRevision
		? formatMessage(messages.revisionChange, { from: props.installedRevision, to: props.revision })
		: formatMessage(messages.revision, { revision: props.revision }),
)
</script>
