<template>
	<ScrollablePanel class="-m-1.5">
		<ul class="m-0 flex list-none flex-col gap-0.5 p-1.5">
			<li v-for="entry in entries" :key="entry.path">
				<component
					:is="interactive ? 'button' : 'div'"
					:type="interactive ? 'button' : undefined"
					class="flex w-full min-w-0 items-center gap-2 border-0 bg-transparent px-2 py-1.5 text-left text-sm font-medium"
					:class="
						interactive
							? 'cursor-pointer rounded text-contrast transition-colors hover:bg-surface-4 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-shadow'
							: 'rounded-lg text-secondary'
					"
					@click="interactive ? emit('select', entry.path) : undefined"
				>
					<Avatar :src="entry.iconUrl" :tint-by="entry.path" size="1.5rem" no-shadow alt="" />
					<span class="min-w-0 flex-1 break-words leading-5 [overflow-wrap:anywhere]">{{
						entry.title
					}}</span>
					<span v-if="!entry.enabled" class="shrink-0 text-xs text-secondary">{{
						formatMessage(relationMessages.disabled)
					}}</span>
				</component>
			</li>
		</ul>
	</ScrollablePanel>
</template>

<script setup lang="ts">
import { Avatar, ScrollablePanel, useVIntl } from '@modrinth/ui'

import type { RelationEntry } from './types'
import { relationMessages } from './use-relation-text'

withDefaults(
	defineProps<{
		entries: RelationEntry[]
		interactive?: boolean
	}>(),
	{ interactive: false },
)

const emit = defineEmits<{
	select: [path: string]
}>()

const { formatMessage } = useVIntl()
</script>
