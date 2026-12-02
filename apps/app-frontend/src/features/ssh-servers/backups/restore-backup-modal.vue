<template>
	<ConfirmModal
		ref="restoreModal"
		:title="formatMessage(messages.title)"
		:description="formatMessage(messages.description)"
		:proceed-label="formatMessage(messages.restore)"
		:proceed-icon="RotateCounterClockwiseIcon"
		:markdown="false"
		@proceed="proceed"
	>
		<div v-if="backup" class="flex flex-col gap-2">
			<span class="font-semibold text-contrast">{{ formatMessage(messages.backupLabel) }}</span>
			<BackupItem :backup="toQueueBackup(backup)" />
		</div>
		<div class="flex flex-col gap-1">
			<Checkbox v-model="deleteExtra" :label="formatMessage(messages.deleteExtra)" />
			<span class="pl-8 text-secondary">
				{{ formatMessage(messages.deleteExtraDescription) }}
			</span>
		</div>
	</ConfirmModal>
	<ConfirmModal
		ref="deleteExtraModal"
		:title="formatMessage(messages.deleteExtraTitle)"
		:description="formatMessage(messages.deleteExtraConfirm)"
		:proceed-label="formatMessage(messages.restoreAndDelete)"
		:proceed-icon="TrashIcon"
		:markdown="false"
		@proceed="emitRestore(true)"
	/>
</template>

<script setup lang="ts">
import { RotateCounterClockwiseIcon, TrashIcon } from '@modrinth/assets'
import { BackupItem, Checkbox, ConfirmModal, defineMessages, useVIntl } from '@modrinth/ui'
import { ref } from 'vue'

import type { SshBackup } from '@/platform/app-lib/ssh-backups/types'

import { toQueueBackup } from './queue-backup'

const emit = defineEmits<{
	restore: [backup: SshBackup, options: { deleteExtra: boolean }]
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	title: { id: 'app.ssh-servers.backups.restore.title', defaultMessage: 'Restore backup' },
	description: {
		id: 'app.ssh-servers.backups.restore.description',
		defaultMessage:
			'The files in this backup replace the ones on the server, and changes made since are lost. A backup of the files being replaced is made first, so this can be undone.',
	},
	backupLabel: { id: 'app.ssh-servers.backups.restore.backup-label', defaultMessage: 'Backup' },
	restore: { id: 'app.ssh-servers.backups.restore.restore', defaultMessage: 'Restore backup' },
	deleteExtra: {
		id: 'app.ssh-servers.backups.restore.delete-extra',
		defaultMessage: 'Delete files that are not in this backup',
	},
	deleteExtraDescription: {
		id: 'app.ssh-servers.backups.restore.delete-extra-description',
		defaultMessage:
			'Makes the server match the backup exactly, instead of only putting its files back.',
	},
	deleteExtraTitle: {
		id: 'app.ssh-servers.backups.restore.delete-extra-title',
		defaultMessage: 'Delete files that are not in the backup',
	},
	deleteExtraConfirm: {
		id: 'app.ssh-servers.backups.restore.delete-extra-confirm',
		defaultMessage:
			'After restoring, every file in the part of the server this backup covers that the backup does not have is permanently deleted. Logs, crash reports and caches are never touched.',
	},
	restoreAndDelete: {
		id: 'app.ssh-servers.backups.restore.restore-and-delete',
		defaultMessage: 'Restore and delete',
	},
})

const restoreModal = ref<InstanceType<typeof ConfirmModal>>()
const deleteExtraModal = ref<InstanceType<typeof ConfirmModal>>()
const backup = ref<SshBackup>()
const deleteExtra = ref(false)

function show(target: SshBackup) {
	backup.value = target
	deleteExtra.value = false
	restoreModal.value?.show()
}

function emitRestore(withDeletion: boolean) {
	if (backup.value) emit('restore', backup.value, { deleteExtra: withDeletion })
}

function proceed() {
	if (deleteExtra.value) deleteExtraModal.value?.show()
	else emitRestore(false)
}

defineExpose({ show })
</script>
