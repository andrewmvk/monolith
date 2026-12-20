<template>
	<div v-if="groups.length > 0" class="@container flex flex-col gap-4">
		<ChangeGroupCard
			v-for="group in groups"
			:key="group.id"
			:model-value="noChoices"
			:group="group"
			:page-size="PAGE_SIZE"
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

import type { ModpackRecord } from '@/platform/app-lib/modpack-history/types'
import ChangeGroupCard from '@/shared/components/change-groups/change-group.vue'
import type { ChangeChoice } from '@/shared/components/change-groups/change-groups'

import { buildJournalGroups } from './change-rows'
import { undoMessages } from './undo-messages'

const props = defineProps<{
	records: ModpackRecord[]
	undo?: { disabledReason: string | null; busy: boolean }
}>()

const emit = defineEmits<{ undo: [recordId: string] }>()

const PAGE_SIZE = 100

const { formatMessage } = useVIntl()

const noChoices: Record<string, ChangeChoice> = {}

const groups = computed(() => buildJournalGroups(props.records, formatMessage))
</script>
