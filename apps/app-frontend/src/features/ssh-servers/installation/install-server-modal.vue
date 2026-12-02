<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header)"
		max-width="30rem"
		:on-hide="() => backupCreator?.cancelBackup()"
	>
		<div v-if="change" class="flex w-[28rem] max-w-full flex-col gap-4">
			<p class="m-0 text-primary">
				{{
					formatMessage(messages.description, {
						platform: platform,
						file: jarName ?? '',
						server: server.name,
					})
				}}
			</p>
			<p class="m-0 text-primary">{{ formatMessage(messages.restart) }}</p>
			<InlineBackupCreator
				ref="backupCreator"
				:backup-name="formatMessage(messages.backupName, { platform })"
				@update:buttons-disabled="buttonsDisabled = $event"
			/>
		</div>
		<template #actions>
			<div class="flex items-center justify-end gap-2">
				<Button type="outlined" @click="modal?.hide()">
					<XIcon />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button type="colored" color="brand" :disabled="buttonsDisabled" @click="confirm">
					<DownloadIcon />
					{{ formatMessage(messages.installButton) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>

<script setup lang="ts">
import { DownloadIcon, XIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	defineMessages,
	InlineBackupCreator,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { computed, ref } from 'vue'

import type { SshInstallationChange } from '@/platform/app-lib/ssh-install/types'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import { platformLabel, useSshInstallPlatforms } from './use-ssh-install'

defineProps<{
	server: SshServer
}>()

const emit = defineEmits<{
	install: [change: SshInstallationChange]
}>()

const { formatMessage } = useVIntl()
const { supportFor } = useSshInstallPlatforms()

const messages = defineMessages({
	header: { id: 'app.ssh-servers.install-server.header', defaultMessage: 'Install server' },
	description: {
		id: 'app.ssh-servers.install-server.description',
		defaultMessage:
			'{platform} will be downloaded from its official source, checked, and written to {server} as {file}.',
	},
	restart: {
		id: 'app.ssh-servers.install-server.restart',
		defaultMessage:
			'Monolith cannot start or restart your server, so restart it on your host to run the new version.',
	},
	backupName: {
		id: 'app.ssh-servers.install-server.backup-name',
		defaultMessage: 'Before installing {platform}',
	},
	installButton: { id: 'app.ssh-servers.install-server.install-button', defaultMessage: 'Install' },
})

const modal = ref<InstanceType<typeof NewModal>>()
const backupCreator = ref<InstanceType<typeof InlineBackupCreator>>()
const buttonsDisabled = ref(false)
const change = ref<SshInstallationChange>()

const platform = computed(() =>
	change.value ? platformLabel(change.value.loader, change.value.game_version) : '',
)
const jarName = computed(() => supportFor(change.value?.loader)?.jar_name ?? null)

function show(requested: SshInstallationChange) {
	change.value = requested
	modal.value?.show()
}

function confirm() {
	if (!change.value) return
	const requested = change.value
	modal.value?.hide()
	emit('install', requested)
}

defineExpose({ show })
</script>
