<template>
	<BackupCreateModal ref="modal" :backups="backups" :create="createBackup" @show="reset">
		<template #options="{ disabled }">
			<div class="mt-2 flex min-w-0 flex-col gap-2">
				<span class="text-lg font-semibold text-contrast">
					{{ formatMessage(messages.includeLabel) }}
				</span>
				<SegmentedControl
					v-model="scope"
					:items="scopes"
					:format-label="scopeLabel"
					:aria-label="formatMessage(messages.includeLabel)"
					:disabled="disabled"
					equal-width
				/>
				<p v-if="scope !== 'custom'" class="m-0 text-secondary">
					{{ formatMessage(scope === 'server' ? messages.serverHint : messages.worldHint) }}
				</p>
				<div
					v-else
					class="max-h-[clamp(160px,calc(100vh-460px),420px)] min-w-0 overflow-y-auto rounded-[20px]"
				>
					<FileTreeSelect
						:key="treeKey"
						v-model="included"
						v-model:excluded-paths="excluded"
						class="min-w-0"
						:items="files"
						:show-modified="false"
						lazy
						@navigate="loadFolder"
					/>
				</div>
			</div>
		</template>
	</BackupCreateModal>
</template>

<script setup lang="ts">
import type { Archon } from '@modrinth/api-client'
import {
	BackupCreateModal,
	defineMessages,
	FileTreeSelect,
	injectNotificationManager,
	SegmentedControl,
	useVIntl,
} from '@modrinth/ui'
import { ref, shallowRef, watch } from 'vue'

import { listSshBackupCandidates } from '@/platform/app-lib/ssh-backups/commands'
import type {
	SshBackupCandidate,
	SshBackupScope,
	SshBackupSelection,
} from '@/platform/app-lib/ssh-backups/types'

import { describeSshError } from '../error-messages'
import { useSshBackups } from './use-ssh-backups'

const props = defineProps<{
	serverId: string
	backups: Archon.BackupsQueue.v1.BackupQueueBackup[]
}>()

const { formatMessage } = useVIntl()
const { addNotification } = injectNotificationManager()
const { createBackup: startBackup } = useSshBackups(() => props.serverId)

const messages = defineMessages({
	includeLabel: {
		id: 'app.ssh-servers.backups.create.include-label',
		defaultMessage: 'What to include',
	},
	scopeServer: {
		id: 'app.ssh-servers.backups.create.scope-server',
		defaultMessage: 'Entire server',
	},
	scopeWorld: { id: 'app.ssh-servers.backups.create.scope-world', defaultMessage: 'World only' },
	scopeCustom: {
		id: 'app.ssh-servers.backups.create.scope-custom',
		defaultMessage: 'Choose files',
	},
	serverHint: {
		id: 'app.ssh-servers.backups.create.server-hint',
		defaultMessage:
			'Everything in the server folder except logs, crash reports and caches. The zip is saved on this computer.',
	},
	worldHint: {
		id: 'app.ssh-servers.backups.create.world-hint',
		defaultMessage:
			'The world folders only: the world, and the Nether and End folders that plugin servers keep next to it.',
	},
	nothingChosen: {
		id: 'app.ssh-servers.backups.create.nothing-chosen',
		defaultMessage: 'Choose at least one file or folder to back up',
	},
	loadFailed: {
		id: 'app.ssh-servers.backups.create.load-failed',
		defaultMessage: 'Failed to list the files of the server',
	},
})

const modal = ref<InstanceType<typeof BackupCreateModal>>()
const scopes: SshBackupScope[] = ['server', 'world', 'custom']
const scope = ref<SshBackupScope>('server')
const files = shallowRef<SshBackupCandidate[]>([])
const included = ref<string[]>([])
const excluded = ref<string[]>([])
const treeKey = ref(0)
const folders = new Map<string, SshBackupCandidate[]>()
let loadId = 0

function scopeLabel(item: SshBackupScope) {
	return formatMessage(
		item === 'server'
			? messages.scopeServer
			: item === 'world'
				? messages.scopeWorld
				: messages.scopeCustom,
	)
}

function reset() {
	scope.value = 'server'
	files.value = []
	included.value = []
	excluded.value = []
	treeKey.value += 1
	folders.clear()
	loadId += 1
}

function normalize(path: string) {
	return path.replaceAll('\\', '/').split('/').filter(Boolean).join('/')
}

async function loadFolder(path: string) {
	const folder = normalize(path)
	const cached = folders.get(folder)
	if (cached) {
		files.value = cached
		return
	}
	const current = loadId
	files.value = []
	try {
		const entries = await listSshBackupCandidates(props.serverId, folder || null)
		if (current !== loadId) return
		folders.set(folder, entries)
		files.value = entries
		if (folder === '') {
			included.value = entries.filter((entry) => entry.defaultSelected).map((entry) => entry.path)
		}
	} catch (error) {
		if (current !== loadId) return
		addNotification({
			title: formatMessage(messages.loadFailed),
			text: describeSshError(error, formatMessage),
			type: 'error',
		})
	}
}

watch(scope, (next) => {
	if (next === 'custom' && !folders.has('')) void loadFolder('')
})

function selection(): SshBackupSelection {
	if (scope.value === 'custom') {
		return { scope: 'custom', included: included.value, excluded: excluded.value }
	}
	return { scope: scope.value }
}

/** Starts the backup and returns at once: its progress is shown on the Backups tab. */
async function createBackup(name: string) {
	if (scope.value === 'custom' && included.value.length === 0) {
		throw new Error(formatMessage(messages.nothingChosen))
	}
	void startBackup(name, selection())
}

defineExpose({
	show: () => modal.value?.show(),
})
</script>
