<template>
	<div class="flex flex-col gap-6">
		<CustomizationsSkeleton
			v-if="!history && historyQuery.isPending.value"
			:automatic="owner.kind === 'instance' && automaticUpdates"
		/>

		<EmptyState
			v-else-if="!history"
			type="error"
			:heading="formatMessage(messages.loadFailedHeading)"
			:description="errorText"
		>
			<template #actions>
				<Button @click="refresh">
					<RefreshCwIcon />
					{{ formatMessage(commonMessages.refreshButton) }}
				</Button>
			</template>
		</EmptyState>

		<template v-else-if="current">
			<div class="flex items-start justify-between gap-4">
				<p class="m-0 min-w-0 text-secondary">
					{{
						formatMessage(messages.intro, { pack: packName(current), version: versionOf(current) })
					}}
				</p>
				<div class="flex shrink-0 items-center gap-2">
					<span class="text-sm text-secondary" role="status">
						{{ reloading ? formatMessage(messages.reloading) : '' }}
					</span>
					<IconButton
						v-tooltip="formatMessage(commonMessages.refreshButton)"
						type="quiet"
						:label="formatMessage(commonMessages.refreshButton)"
						:disabled="reloading"
						@click="refresh"
					>
						<SpinnerIcon v-if="reloading" class="animate-spin" aria-hidden="true" />
						<RefreshCwIcon v-else aria-hidden="true" />
					</IconButton>
				</div>
			</div>
			<p v-if="current.summary.baseline_missing" class="m-0 text-secondary">
				{{ formatMessage(messages.baselineMissing) }}
			</p>
			<div
				v-if="owner.kind === 'instance' && automaticUpdates"
				class="flex items-center justify-between gap-6"
			>
				<div class="flex flex-col gap-1">
					<h2 class="m-0 text-base font-medium text-contrast">
						{{ formatMessage(messages.automatic) }}
					</h2>
					<span class="text-sm text-secondary">{{
						formatMessage(messages.automaticDescription)
					}}</span>
				</div>
				<Toggle
					id="modpack-history-automatic"
					:model-value="current.summary.update_mode === 'automatic'"
					@update:model-value="actions.setAutomatic"
				/>
			</div>
			<JournalGroups
				v-if="current.records.length > 0"
				class="transition-opacity duration-200 motion-reduce:transition-none"
				:class="{ 'opacity-50': reloading }"
				:aria-busy="reloading"
				:records="current.records"
				:sharing="sharing"
				:undo="{
					disabledReason: currentUndoReason,
					busy: undoMutation.isPending.value || reloading,
				}"
				@undo="askUndo"
				@share="setShared"
			/>
			<CustomizationsSkeleton
				v-else-if="reloading && !current.summary.baseline_missing"
				:header="false"
			/>
			<EmptyState
				v-else-if="!current.summary.baseline_missing"
				:heading="formatMessage(messages.emptyHeading)"
				:description="formatMessage(messages.emptyDescription)"
			/>
		</template>

		<EmptyState
			v-else
			:heading="formatMessage(messages.noPackHeading)"
			:description="formatMessage(messages.noPackDescription)"
		/>

		<ConfirmModal
			ref="undoModal"
			:title="formatMessage(undoMessages.confirmTitle)"
			:description="
				formatMessage(undoMessages.confirmDescription, {
					label: pendingUndo?.label ?? '',
					name: ownerName,
				})
			"
			:proceed-label="formatMessage(undoMessages.confirmProceed)"
			:markdown="false"
			@proceed="confirmUndo"
		/>
	</div>
</template>

<script setup lang="ts">
import { RefreshCwIcon, SpinnerIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	ConfirmModal,
	EmptyState,
	IconButton,
	Toggle,
	useVIntl,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, ref, watch } from 'vue'

import type {
	ModpackHistory,
	ModpackOwner,
	ModpackRecord,
} from '@/platform/app-lib/modpack-history/types'

import { customizationsMessages as messages } from './customizations-messages'
import CustomizationsSkeleton from './customizations-settings.Skeleton.vue'
import { describeModpackHistoryError, useModpackHistoryFailureNotifier } from './error-messages'
import JournalGroups from './journal-groups.vue'
import {
	modpackHistoryKeys,
	reconciledModpackHistoryQueryOptions,
	storedModpackHistoryQueryOptions,
} from './queries'
import { undoMessages } from './undo-messages'
import { useConfigSharing } from './use-config-sharing'
import { useHistoryActions } from './use-history-actions'
import { useUndoModpackChange } from './use-undo-modpack-change'

const props = withDefaults(
	defineProps<{
		owner: ModpackOwner
		ownerName: string
		automaticUpdates?: boolean
		undoBlockedReason?: string | null
	}>(),
	{ automaticUpdates: true, undoBlockedReason: null },
)

const { formatMessage } = useVIntl()
const queryClient = useQueryClient()
const notifyFailure = useModpackHistoryFailureNotifier()
const actions = useHistoryActions(() => props.owner)
const undoMutation = useUndoModpackChange(
	() => props.owner,
	() => props.ownerName,
)

const undoModal = ref<InstanceType<typeof ConfirmModal>>()
const pendingUndo = ref<ModpackRecord>()

const storedQuery = useQuery(computed(() => storedModpackHistoryQueryOptions(props.owner)))
const historyQuery = useQuery(computed(() => reconciledModpackHistoryQueryOptions(props.owner)))
const history = computed(() => historyQuery.data.value ?? storedQuery.data.value)
const current = computed(() => history.value?.current ?? null)
const reloading = computed(() => historyQuery.isFetching.value)
const errorText = computed(() =>
	historyQuery.error.value
		? describeModpackHistoryError(historyQuery.error.value, formatMessage)
		: '',
)
const { sharing, setShared } = useConfigSharing(
	() => props.owner,
	() => current.value?.records ?? [],
)
const currentUndoReason = computed(() => {
	const summary = current.value?.summary
	if (!summary?.active) return formatMessage(undoMessages.inactive)
	if (summary.baseline_missing) return formatMessage(undoMessages.baselineMissing)
	return props.undoBlockedReason
})

watch(historyQuery.data, (data) => {
	if (data) queryClient.setQueryData(modpackHistoryKeys.stored(props.owner), data)
})

function packName(entry: ModpackHistory) {
	return entry.summary.identity.pack_name
}

function versionOf(entry: ModpackHistory) {
	return entry.summary.version?.label ?? ''
}

async function refresh() {
	const result = await historyQuery.refetch()
	if (result.isError && result.data) {
		notifyFailure(formatMessage(messages.refreshFailed), result.error)
	}
}

function askUndo(recordId: string) {
	const record = current.value?.records.find((candidate) => candidate.id === recordId)
	if (!record) return
	if (record.kind === 'content_added' || record.kind === 'file_added') {
		pendingUndo.value = record
		undoModal.value?.show()
		return
	}
	undoMutation.mutate(record.id)
}

function confirmUndo() {
	if (pendingUndo.value) undoMutation.mutate(pendingUndo.value.id)
}
</script>
