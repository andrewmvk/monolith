<template>
	<JoinInviteModal ref="joinModal" />
	<ContentDiffModal
		ref="updateModal"
		:header="
			formatMessage(updateMode === 'play' ? messages.titlePlay : commonMessages.updateButton)
		"
		:diffs="updateDiffs"
		:added-label="formatMessage(messages.added)"
		:confirm-label="
			formatMessage(updateMode === 'play' ? messages.confirmPlay : commonMessages.updateButton)
		"
		:confirm-icon="DownloadIcon"
		:secondary-label="canPlayAsIs ? formatMessage(messages.playAsIs) : undefined"
		show-external-warnings
		hide-diffs
		wide
		@confirm="confirmUpdate"
		@secondary="playWithoutUpdating"
		@cancel="discardPending"
	>
		<template #intro>
			<UpdateSummary
				:server-name="serverName"
				:revision="revision"
				:installed-revision="installedRevision"
				:changelog="changelog"
			/>
		</template>
		<template #extra>
			<div class="flex flex-col gap-4 pt-4">
				<UpdateChanges
					v-model="configChoices"
					:diffs="inviteDiffs"
					:configs="configPlan?.changes ?? []"
				/>
				<CustomFiles :files="updateFiles" />
			</div>
		</template>
	</ContentDiffModal>
	<ConfigReplaceConfirm
		ref="replaceModal"
		:count="replacedFiles"
		@proceed="startUpdate"
		@dismiss="replaceDismissed"
	/>
</template>

<script setup lang="ts">
import { DownloadIcon } from '@modrinth/assets'
import {
	commonMessages,
	type ContentDiffItem,
	ContentDiffModal,
	defineMessages,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, ref } from 'vue'

import type { ConfigPlan, InviteDiff, InviteFile } from '@/platform/app-lib/server-invites/types'

import {
	type ConfigApplyRequest,
	type ConfigChoice,
	configRequest,
	defaultConfigChoices,
	replacedCount,
} from './config-apply'
import ConfigReplaceConfirm from './config-replace-confirm.vue'
import CustomFiles from './custom-files.vue'
import JoinInviteModal from './join-invite-modal.vue'
import { serverInviteKeys } from './queries'
import UpdateChanges from './update-changes.vue'
import UpdateSummary from './update-summary.vue'
import {
	type InviteModals,
	type UpdateMode,
	type UpdateOffer,
	useServerInvites,
} from './use-server-invites'

const { formatMessage } = useVIntl()
const joinModal = ref<InstanceType<typeof JoinInviteModal>>()
const updateModal = ref<InstanceType<typeof ContentDiffModal>>()
const updateDiffs = ref<ContentDiffItem[]>([])
const inviteDiffs = ref<InviteDiff[]>([])
const updateFiles = ref<InviteFile[]>([])
const updateMode = ref<UpdateMode>('play')
const serverName = ref('')
const revision = ref(0)
const installedRevision = ref<number | null>(null)
const changelog = ref<string | null>(null)
const canPlayAsIs = ref(false)
const replaceModal = ref<InstanceType<typeof ConfigReplaceConfirm>>()
const configPlan = ref<ConfigPlan>()
const configChoices = ref<Record<string, ConfigChoice>>({})
const replacedFiles = computed(() => replacedCount(configPlan.value, configChoices.value))
let replacing = false
let pendingUpdate: ((config?: ConfigApplyRequest) => Promise<void>) | undefined
let pendingPlayAsIs: (() => Promise<void>) | undefined

const messages = defineMessages({
	titlePlay: { id: 'server-invites.update.title', defaultMessage: 'Update to play' },
	confirmPlay: { id: 'server-invites.update.confirm-play', defaultMessage: 'Update and play' },
	added: { id: 'server-invites.update.added', defaultMessage: 'Added' },
	playAsIs: { id: 'server-invites.update.play-as-is', defaultMessage: 'Play without updating' },
})

function toDiffItems(diffs: InviteDiff[]): ContentDiffItem[] {
	return diffs.map((diff) => ({
		type: diff.kind,
		fileName: diff.file_name ? encodeURIComponent(diff.file_name) : undefined,
		currentVersionName: diff.current_version_name ?? undefined,
		newVersionName: diff.new_version_name ?? undefined,
		fileCount: diff.file_count ?? undefined,
		fileNames: diff.file_names ?? undefined,
		external: diff.external,
		dependency: diff.dependency || undefined,
	}))
}

const modals = computed<InviteModals>(() => ({
	showJoin: (preview, confirm) => joinModal.value?.show(preview, confirm),
	showUpdate: ({ update, mode, confirm, playAsIs }: UpdateOffer) => {
		updateMode.value = mode
		pendingUpdate = confirm
		pendingPlayAsIs = mode === 'play' ? playAsIs : undefined
		canPlayAsIs.value = mode === 'play' && !!playAsIs
		configPlan.value = update.config ?? undefined
		configChoices.value = defaultConfigChoices(update.config)
		replacing = false
		updateDiffs.value = toDiffItems(update.preview.diffs)
		inviteDiffs.value = update.preview.diffs
		updateFiles.value = update.preview.files
		serverName.value = update.preview.server_name
		revision.value = update.revision
		installedRevision.value = update.preview.installed_revision
		changelog.value = update.changelog
		updateModal.value?.show()
	},
}))

const invites = useServerInvites(modals)

defineExpose({ invites })

function discardPending() {
	if (replacing) return
	pendingUpdate = undefined
	pendingPlayAsIs = undefined
}

function runPending(run: (() => Promise<void>) | undefined) {
	discardPending()
	if (run) void run().catch(() => undefined)
}

function confirmUpdate() {
	if (replacedFiles.value > 0) {
		replacing = true
		replaceModal.value?.show()
		return
	}
	startUpdate()
}

function startUpdate() {
	const run = pendingUpdate
	const plan = configPlan.value
	const request = plan ? configRequest(plan, configChoices.value) : undefined
	replacing = false
	discardPending()
	if (run) void run(request).catch(() => undefined)
}

function replaceDismissed() {
	replacing = false
	updateModal.value?.show()
}
const playWithoutUpdating = () => {
	runPending(pendingPlayAsIs)
}

useQuery({
	queryKey: serverInviteKeys.updates(),
	queryFn: invites.checkAll,
	refetchInterval: 60 * 60 * 1000,
	refetchOnWindowFocus: false,
	staleTime: 60 * 60 * 1000,
	retry: false,
})
</script>
