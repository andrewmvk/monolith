<template>
	<div v-if="groups.length > 0" class="@container flex flex-col gap-4">
		<ChangeGroupCard
			v-for="group in groups"
			:key="group.id"
			:model-value="noChoices"
			:group="group"
			:page-size="PAGE_SIZE"
		>
			<template v-if="undo" #row-action="{ row, nested }">
				<div class="flex items-center gap-3">
					<label
						v-if="!nested && isSendable(row)"
						class="flex cursor-pointer items-center gap-2 text-xs text-secondary"
					>
						{{ formatMessage(messages.sendToPlayers) }}
						<Toggle
							small
							:model-value="sharing?.[row.fullPath ?? '']"
							@update:model-value="emit('share', row.fullPath ?? '', $event === true)"
						/>
					</label>
					<IconButton
						v-if="!row.children"
						v-tooltip="undo.disabledReason ?? formatMessage(undoMessages.button)"
						type="quiet"
						size="sm"
						:label="formatMessage(undoMessages.button)"
						:disabled="!!undo.disabledReason || undo.busy"
						@click="emit('undo', row.id)"
					>
						<UndoIcon aria-hidden="true" />
					</IconButton>
				</div>
			</template>
		</ChangeGroupCard>
	</div>
</template>

<script setup lang="ts">
import { UndoIcon } from '@modrinth/assets'
import { IconButton, Toggle, useVIntl } from '@modrinth/ui'
import { computed } from 'vue'

import type { ModpackRecord } from '@/platform/app-lib/modpack-history/types'
import ChangeGroupCard from '@/shared/components/change-groups/change-group.vue'
import type { ChangeChoice, ChangeRow } from '@/shared/components/change-groups/change-groups'

import { buildJournalGroups } from './change-rows'
import { customizationsMessages as messages } from './customizations-messages'
import { undoMessages } from './undo-messages'

const props = defineProps<{
	records: ModpackRecord[]
	undo?: { disabledReason: string | null; busy: boolean }
	/** The files players can be given, by path, and whether they are. */
	sharing?: Record<string, boolean>
}>()

const emit = defineEmits<{
	undo: [recordId: string]
	share: [path: string, shared: boolean]
}>()

const PAGE_SIZE = 100

const { formatMessage } = useVIntl()

const noChoices: Record<string, ChangeChoice> = {}

const groups = computed(() => buildJournalGroups(props.records, formatMessage))

function isSendable(row: ChangeRow) {
	return props.sharing?.[row.fullPath ?? ''] !== undefined
}
</script>
