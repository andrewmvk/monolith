<template>
	<span
		v-if="kinds.length > 0"
		v-tooltip="tooltip"
		role="img"
		tabindex="0"
		:aria-label="tooltip"
		class="inline-flex size-5 shrink-0 cursor-help items-center justify-center"
	>
		<component
			:is="changeSymbols.yours.icon"
			class="pointer-events-none size-4"
			:class="changeSymbols.yours.tone"
		/>
	</span>
</template>

<script setup lang="ts">
import { defineMessages, useVIntl } from '@modrinth/ui'
import { computed } from 'vue'

import type { RecordKind } from '@/platform/app-lib/modpack-history/types'
import { changeSymbols } from '@/shared/components/change-groups/change-symbols'

import { yourChangeMessages } from './change-messages'

const props = defineProps<{ kinds: RecordKind[] }>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	changed: {
		id: 'modpack-history.pack-change.tooltip',
		defaultMessage: 'Changed from the modpack: {changes}',
	},
})

const tooltip = computed(() =>
	formatMessage(messages.changed, {
		changes: props.kinds.map((kind) => formatMessage(yourChangeMessages[kind])).join(', '),
	}),
)
</script>
