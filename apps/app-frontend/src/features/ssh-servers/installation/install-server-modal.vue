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
					formatMessage(installerOnly ? messages.installerDescription : messages.description, {
						platform: platform,
						file: jarName ?? '',
						server: server.name,
					})
				}}
			</p>
			<p v-if="!installerOnly" class="m-0 text-primary">
				{{ formatMessage(messages.script) }}
			</p>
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
	installerDescription: {
		id: 'app.ssh-servers.install-server.installer-description',
		defaultMessage:
			'The official {platform} installer will be downloaded to {server}, with a start.sh that runs it on the first start. Forge before 1.17 has to be installed on your host.',
	},
	script: {
		id: 'app.ssh-servers.install-server.script',
		defaultMessage: 'A start.sh that runs the jar is added unless the server has one.',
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
const installerOnly = computed(() => supportFor(change.value?.loader)?.installer_only === true)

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
