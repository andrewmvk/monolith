<template>
	<div v-if="groups.length > 0" class="@container flex flex-col gap-3">
		<ChangeGroupCard
			v-for="group in groups"
			:key="group.id"
			:model-value="noChoices"
			:group="group"
		>
			<template v-if="undo" #row-action="{ row }">
				<IconButton
					v-tooltip="undo.disabledReason ?? formatMessage(undoMessages.button)"
					type="quiet"
					size="sm"
					:label="formatMessage(undoMessages.button)"
					:disabled="!!undo.disabledReason || undo.busy"
					@click="emit('undo', row.id)"
				>
					<UndoIcon aria-hidden="true" />
				</IconButton>
			</template>
		</ChangeGroupCard>
	</div>
</template>

<script setup lang="ts">
import { UndoIcon } from '@modrinth/assets'
import { IconButton, useVIntl } from '@modrinth/ui'
import { computed } from 'vue'

import ChangeGroupCard from '@/features/server-invites/change-group.vue'
import type { ConfigChoice } from '@/features/server-invites/config-apply'
import type { ModpackRecord } from '@/platform/app-lib/modpack-history/types'

import { buildJournalGroups } from './change-rows'
import { undoMessages } from './undo-messages'

const props = defineProps<{
	records: ModpackRecord[]
	undo?: { disabledReason: string | null; busy: boolean }
}>()

const emit = defineEmits<{ undo: [recordId: string] }>()

const { formatMessage } = useVIntl()

const noChoices: Record<string, ConfigChoice> = {}

const groups = computed(() => buildJournalGroups(props.records, formatMessage))
</script>
