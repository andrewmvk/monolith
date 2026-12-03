<template>
	<div v-if="error" class="flex w-full justify-center p-4">
		<ErrorInformationCard
			:title="formatMessage(messages.loadErrorTitle)"
			:description="formatMessage(messages.loadErrorDescription)"
			:icon="IssuesIcon"
			:error-details="[
				{ label: formatMessage(commonMessages.errorLabel), value: error.message, type: 'block' },
			]"
			:action="{ label: formatMessage(commonMessages.retryButton), onClick: () => query.refetch() }"
		/>
	</div>

	<ReadyTransition v-else :pending="isPending">
		<div class="flex flex-col gap-6">
			<BackupAdmonition
				v-for="entry in entries"
				:key="entry.key"
				:item="entry"
				:dismissible="false"
				:cancelling="cancelling"
				@cancel="cancel(entry.key)"
			/>

			<div class="grid gap-3 md:grid-cols-2">
				<ServerStatCard
					:title="formatMessage(messages.backupsTitle)"
					:icon="SaveIcon"
					:value="String(backups.length)"
					:secondary="formatMessage(messages.backupsDescription)"
				/>
				<ServerStatCard
					:title="formatMessage(messages.storageTitle)"
					:icon="DatabaseBackupIcon"
					:value="formatBytes(totalSize)"
					:secondary="formatMessage(messages.storageDescription)"
				/>
			</div>

			<section class="flex flex-col gap-4">
				<h2 class="m-0 text-2xl font-semibold text-contrast">
					{{ formatMessage(messages.historyTitle) }}
				</h2>

				<div class="flex flex-col gap-2 md:flex-row">
					<Input
						v-model="search"
						:icon="SearchIcon"
						type="search"
						size="medium"
						wrapper-class="min-w-0 md:flex-1"
						:placeholder="formatMessage(messages.searchPlaceholder, { count: backups.length })"
						:aria-label="formatMessage(messages.searchLabel)"
						:clear-label="formatMessage(commonMessages.clearButton)"
						clearable
					/>
					<Button
						v-tooltip="createDisabledReason"
						type="colored"
						color="brand"
						size="lg"
						class="shrink-0"
						:disabled="!!createDisabledReason"
						@click="createModal?.show()"
					>
						<PlusIcon aria-hidden="true" />
						{{ formatMessage(messages.createBackup) }}
					</Button>
				</div>

				<EmptyState
					v-if="backups.length === 0"
					type="empty-inbox"
					:heading="formatMessage(messages.emptyHeading)"
					:description="formatMessage(messages.emptyDescription)"
				/>
				<BackupHistoryTable
					v-else
					v-model:selected-ids="selectedIds"
					:backups="filteredBackups"
					:sizes="sizes"
					:restore-disabled="restoreDisabledReason"
					:can-manage="true"
					:can-download="true"
					@download="(backup) => saveBackup(byId(backup.id))"
					@restore="(backup) => restoreModal?.show(byId(backup.id))"
					@rename="(backup) => renameModal?.show(backup)"
					@delete="(backup) => confirmDelete([byId(backup.id)])"
				/>
			</section>
		</div>

		<FloatingActionBar
			:shown="selectedBackups.length > 0"
			:aria-label="formatMessage(messages.selectedCount, { count: selectedBackups.length })"
		>
			<span class="px-4 py-2.5 font-semibold tabular-nums text-contrast">
				{{ formatMessage(messages.selectedCount, { count: selectedBackups.length }) }}
			</span>
			<div class="mx-1 h-6 w-px bg-surface-5" />
			<Button type="quiet" :disabled="deleting" @click="selectedIds = []">
				{{ formatMessage(commonMessages.clearButton) }}
			</Button>
			<Button
				type="quiet"
				color="red"
				interaction="filled"
				class="ml-auto"
				:disabled="isBusy"
				:loading="deleting"
				@click="confirmDelete(selectedBackups)"
			>
				<TrashIcon aria-hidden="true" />
				{{ formatMessage(commonMessages.deleteLabel) }}
			</Button>
		</FloatingActionBar>

		<CreateBackupModal ref="createModal" :server-id="serverId" :backups="queueBackups" />
		<BackupRenameModal ref="renameModal" :backups="queueBackups" :rename="renameBackup" />
		<RestoreBackupModal ref="restoreModal" @restore="restore" />
		<ConfirmModal
			ref="deleteModal"
			:title="formatMessage(messages.deleteTitle, { count: pendingDeletion.length })"
			:description="deleteDescription"
			:proceed-label="formatMessage(messages.deleteConfirm, { count: pendingDeletion.length })"
			:markdown="false"
			@proceed="deletePending"
		/>
	</ReadyTransition>
</template>

<script setup lang="ts">
import {
	DatabaseBackupIcon,
	IssuesIcon,
	PlusIcon,
	SaveIcon,
	SearchIcon,
	TrashIcon,
} from '@modrinth/assets'
import {
	BackupAdmonition,
	BackupHistoryTable,
	BackupRenameModal,
	Button,
	commonMessages,
	ConfirmModal,
	defineMessages,
	EmptyState,
	ErrorInformationCard,
	FloatingActionBar,
	Input,
	ReadyTransition,
	ServerStatCard,
	useFormatBytes,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, ref, watch } from 'vue'

import type { SshBackup } from '@/platform/app-lib/ssh-backups/types'

import CreateBackupModal from '../backups/create-backup-modal.vue'
import { sshBackupsQueryOptions } from '../backups/queries'
import { toQueueBackup } from '../backups/queue-backup'
import RestoreBackupModal from '../backups/restore-backup-modal.vue'
import { useSshBackups } from '../backups/use-ssh-backups'
import { useSshServerState } from '../console/use-ssh-server-state'
import { injectSshServerPage } from './context'

const { formatMessage } = useVIntl()
const formatBytes = useFormatBytes()

const messages = defineMessages({
	loadErrorTitle: {
		id: 'app.ssh-servers.backups.load-error-title',
		defaultMessage: 'Failed to load backups',
	},
	loadErrorDescription: {
		id: 'app.ssh-servers.backups.load-error-description',
		defaultMessage: "We couldn't load this server's backups.",
	},
	backupsTitle: { id: 'app.ssh-servers.backups.backups-title', defaultMessage: 'Backups' },
	backupsDescription: {
		id: 'app.ssh-servers.backups.backups-description',
		defaultMessage: 'Kept until you delete them',
	},
	storageTitle: { id: 'app.ssh-servers.backups.storage-title', defaultMessage: 'Storage' },
	storageDescription: {
		id: 'app.ssh-servers.backups.storage-description',
		defaultMessage: 'Used on this computer',
	},
	historyTitle: { id: 'app.ssh-servers.backups.history-title', defaultMessage: 'Backup history' },
	searchPlaceholder: {
		id: 'app.ssh-servers.backups.search-placeholder',
		defaultMessage: 'Search {count, plural, one {# backup} other {# backups}}...',
	},
	searchLabel: { id: 'app.ssh-servers.backups.search-label', defaultMessage: 'Search backups' },
	createBackup: { id: 'app.ssh-servers.backups.create-backup', defaultMessage: 'Create backup' },
	emptyHeading: { id: 'app.ssh-servers.backups.empty-heading', defaultMessage: 'No backups yet' },
	emptyDescription: {
		id: 'app.ssh-servers.backups.empty-description',
		defaultMessage: 'Create your first backup',
	},
	selectedCount: {
		id: 'app.ssh-servers.backups.selected-count',
		defaultMessage: '{count, plural, one {# backup selected} other {# backups selected}}',
	},
	operationInProgress: {
		id: 'app.ssh-servers.backups.operation-in-progress',
		defaultMessage: 'A backup operation is already in progress',
	},
	restoreWhileRunning: {
		id: 'app.ssh-servers.backups.restore-while-running',
		defaultMessage: 'Stop your server before restoring a backup',
	},
	checkingStatus: {
		id: 'app.ssh-servers.backups.checking-status',
		defaultMessage: 'Checking whether the server is running',
	},
	deleteTitle: {
		id: 'app.ssh-servers.backups.delete-title',
		defaultMessage: 'Delete {count, plural, one {backup} other {backups}}',
	},
	deleteDescriptionOne: {
		id: 'app.ssh-servers.backups.delete-description-one',
		defaultMessage: '{name} will be permanently deleted from this computer.',
	},
	deleteDescriptionMany: {
		id: 'app.ssh-servers.backups.delete-description-many',
		defaultMessage: '{count} backups will be permanently deleted from this computer.',
	},
	deleteConfirm: {
		id: 'app.ssh-servers.backups.delete-confirm',
		defaultMessage: 'Delete {count, plural, one {backup} other {# backups}}',
	},
})

const serverPage = injectSshServerPage()
const serverId = computed(() => serverPage.server.value?.id ?? '')

const query = useQuery(
	computed(() => sshBackupsQueryOptions(serverId.value, serverId.value !== '')),
)
const backups = computed(() => query.data.value ?? [])
const error = computed(() => query.error.value)
const isPending = computed(() => query.data.value === undefined && !query.error.value)

const {
	isBusy,
	cancelling,
	entries,
	cancel,
	restoreBackup,
	renameBackup,
	deleteBackups,
	saveBackup,
} = useSshBackups(serverId)
const { isRunning, status } = useSshServerState()

const queueBackups = computed(() => backups.value.map(toQueueBackup))
const sizes = computed(() => Object.fromEntries(backups.value.map((b) => [b.id, b.size])))
const totalSize = computed(() => backups.value.reduce((total, backup) => total + backup.size, 0))

function byId(id: string) {
	return backups.value.find((backup) => backup.id === id)!
}

const search = ref('')
const filteredBackups = computed(() => {
	const term = search.value.trim().toLowerCase()
	if (!term) return queueBackups.value
	return queueBackups.value.filter((backup) => backup.name.toLowerCase().includes(term))
})

const selectedIds = ref<string[]>([])
const selectedBackups = computed(() =>
	backups.value.filter((backup) => selectedIds.value.includes(backup.id)),
)
watch(backups, (current) => {
	selectedIds.value = selectedIds.value.filter((id) => current.some((backup) => backup.id === id))
})

const createDisabledReason = computed(() =>
	isBusy.value ? formatMessage(messages.operationInProgress) : undefined,
)
const restoreDisabledReason = computed(() => {
	if (isBusy.value) return formatMessage(messages.operationInProgress)
	if (isRunning.value) return formatMessage(messages.restoreWhileRunning)
	if (status.value === undefined) return formatMessage(messages.checkingStatus)
	return undefined
})

const createModal = ref<InstanceType<typeof CreateBackupModal>>()
const renameModal = ref<InstanceType<typeof BackupRenameModal>>()
const restoreModal = ref<InstanceType<typeof RestoreBackupModal>>()
const deleteModal = ref<InstanceType<typeof ConfirmModal>>()

function restore(backup: SshBackup, options: { deleteExtra: boolean }) {
	void restoreBackup(backup, { deleteExtra: options.deleteExtra, safetyBackup: true })
}

const pendingDeletion = ref<SshBackup[]>([])
const deleting = ref(false)
const deleteDescription = computed(() =>
	pendingDeletion.value.length === 1
		? formatMessage(messages.deleteDescriptionOne, { name: pendingDeletion.value[0].name })
		: formatMessage(messages.deleteDescriptionMany, { count: pendingDeletion.value.length }),
)

function confirmDelete(toDelete: SshBackup[]) {
	if (toDelete.length === 0) return
	pendingDeletion.value = toDelete
	deleteModal.value?.show()
}

async function deletePending() {
	const ids = pendingDeletion.value.map((backup) => backup.id)
	deleting.value = true
	try {
		if (await deleteBackups(ids)) {
			selectedIds.value = selectedIds.value.filter((id) => !ids.includes(id))
		}
	} finally {
		deleting.value = false
	}
}
</script>
