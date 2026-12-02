<template>
	<NewModal ref="modal" :header="formatMessage(messages.header)" max-width="30rem">
		<div v-if="preview" class="flex w-[28rem] max-w-full flex-col gap-4">
			<div class="flex flex-col gap-1">
				<span class="text-lg font-semibold text-contrast">
					{{ preview.name }}
					<span class="font-normal text-secondary">{{ preview.version_id }}</span>
				</span>
				<p v-if="preview.summary" class="m-0 text-secondary">{{ preview.summary }}</p>
			</div>
			<ul class="m-0 flex list-none flex-col gap-1.5 p-0">
				<li v-if="contentSummary">{{ contentSummary }}</li>
				<li v-if="sidesSummary">{{ sidesSummary }}</li>
				<li v-if="madeFor" class="text-secondary">{{ madeFor }}</li>
				<li v-if="serverRuns" class="text-secondary">{{ serverRuns }}</li>
			</ul>
			<Checkbox
				v-if="preview.files > 0"
				v-model="includeFiles"
				:label="formatMessage(messages.includeFiles, { count: preview.files })"
			/>
		</div>
		<template #actions>
			<div class="flex items-center justify-end gap-2">
				<Button type="outlined" @click="modal?.hide()">
					<XIcon />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button type="colored" color="brand" :disabled="!preview" @click="startImport">
					<ImportIcon />
					{{ formatMessage(messages.importButton) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>

<script setup lang="ts">
import { ImportIcon, XIcon } from '@modrinth/assets'
import {
	Button,
	Checkbox,
	commonMessages,
	defineMessages,
	injectNotificationManager,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { computed, ref } from 'vue'

import { previewSshPack } from '@/platform/app-lib/ssh-content/commands'
import type { SshPackPreview } from '@/platform/app-lib/ssh-content/types'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'
import { pickLocalPaths } from '@/platform/native-paths'

import { describeSshError } from '../error-messages'
import { platformLabel } from '../installation/use-ssh-install'
import { summarizeContentCounts } from './summarize-content-counts'
import { useSshPackTransfer } from './use-ssh-pack-transfer'

const props = defineProps<{
	server: SshServer
}>()

const { formatMessage } = useVIntl()
const { addNotification } = injectNotificationManager()
const transfer = useSshPackTransfer()

const messages = defineMessages({
	header: { id: 'app.ssh-servers.import-pack.header', defaultMessage: 'Import modpack' },
	importButton: { id: 'app.ssh-servers.import-pack.import-button', defaultMessage: 'Import' },
	readFailed: {
		id: 'app.ssh-servers.import-pack.read-failed',
		defaultMessage: 'This modpack could not be read',
	},
	bothSides: {
		id: 'app.ssh-servers.import-pack.both-sides',
		defaultMessage: '{count} for the server and players',
	},
	serverSide: {
		id: 'app.ssh-servers.import-pack.server-side',
		defaultMessage: '{count} for the server only',
	},
	clientSide: {
		id: 'app.ssh-servers.import-pack.client-side',
		defaultMessage: '{count} for players only',
	},
	madeFor: { id: 'app.ssh-servers.import-pack.made-for', defaultMessage: 'Made for {platform}' },
	serverRuns: {
		id: 'app.ssh-servers.import-pack.server-runs',
		defaultMessage: 'This server runs {platform}',
	},
	includeFiles: {
		id: 'app.ssh-servers.import-pack.include-files',
		defaultMessage:
			'Also copy {count, plural, one {# configuration file} other {# configuration files}}, replacing the ones on the server',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const preview = ref<SshPackPreview>()
const path = ref('')
const includeFiles = ref(false)

const contentSummary = computed(() =>
	preview.value ? summarizeContentCounts(preview.value, formatMessage) : '',
)

const sidesSummary = computed(() => {
	const value = preview.value
	if (!value) return ''
	return [
		value.both > 0 ? formatMessage(messages.bothSides, { count: value.both }) : null,
		value.server_only > 0 ? formatMessage(messages.serverSide, { count: value.server_only }) : null,
		value.client_only > 0 ? formatMessage(messages.clientSide, { count: value.client_only }) : null,
	]
		.filter(Boolean)
		.join(', ')
})

const madeFor = computed(() => {
	const value = preview.value
	const platform = value ? platformLabel(value.loader, value.game_version) : ''
	return platform ? formatMessage(messages.madeFor, { platform }) : ''
})

const differsFromServer = computed(() => {
	const value = preview.value
	if (!value) return false
	const gameVersionDiffers =
		!!value.game_version &&
		!!props.server.game_version &&
		value.game_version !== props.server.game_version
	const loaderDiffers =
		!!value.loader && !!props.server.loader && value.loader !== props.server.loader.toLowerCase()
	return gameVersionDiffers || loaderDiffers
})

const serverRuns = computed(() =>
	differsFromServer.value
		? formatMessage(messages.serverRuns, {
				platform: platformLabel(props.server.loader, props.server.game_version),
			})
		: '',
)

/** Asks for a `.mrpack`, unless one is given, and shows what is in it. */
async function show(file?: string) {
	const chosen = file ?? (await pickLocalPaths('files', ['mrpack']))[0]
	if (!chosen) return
	try {
		preview.value = await previewSshPack(chosen)
	} catch (error) {
		addNotification({
			title: formatMessage(messages.readFailed),
			text: describeSshError(error, formatMessage),
			type: 'error',
		})
		return
	}
	path.value = chosen
	includeFiles.value = false
	modal.value?.show()
}

function startImport() {
	const value = preview.value
	if (!value) return
	modal.value?.hide()
	void transfer.importPack(props.server, path.value, value.name, includeFiles.value)
}

defineExpose({ show })
</script>
