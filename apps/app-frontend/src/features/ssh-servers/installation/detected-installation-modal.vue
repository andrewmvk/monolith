<template>
	<NewModal ref="modal" :header="formatMessage(messages.header)" max-width="30rem">
		<div v-if="detected" class="flex w-[28rem] max-w-full flex-col gap-4">
			<p class="m-0 text-primary">{{ formatMessage(messages.description) }}</p>
			<div
				class="flex flex-col gap-2.5 rounded-[20px] border border-solid border-surface-5 bg-surface-3 p-4"
			>
				<div v-for="row in rows" :key="row.label" class="flex items-center justify-between gap-4">
					<span class="text-primary">{{ row.label }}</span>
					<span class="font-semibold text-contrast">{{ row.value }}</span>
				</div>
			</div>
			<ul class="m-0 flex list-none flex-col gap-1 p-0 text-sm text-secondary">
				<li v-for="item in detected.evidence" :key="`${item.field}-${item.detail}`">
					{{ describeEvidence(item) }}
				</li>
			</ul>
		</div>
		<template #actions>
			<div class="flex items-center justify-end gap-2">
				<Button type="outlined" @click="modal?.hide()">
					<XIcon />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button type="colored" color="brand" :disabled="!detected" @click="accept">
					<CheckIcon />
					{{ formatMessage(messages.useButton) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>

<script setup lang="ts">
import { CheckIcon, XIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	defineMessages,
	formatLoaderLabel,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { computed, ref } from 'vue'

import type {
	SshDetectedInstallation,
	SshDetectionEvidence,
} from '@/platform/app-lib/ssh-install/types'

import { platformHasLoaderVersion } from './platforms'

const emit = defineEmits<{
	accept: [detected: SshDetectedInstallation]
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	header: { id: 'app.ssh-servers.detected.header', defaultMessage: 'Detected installation' },
	description: {
		id: 'app.ssh-servers.detected.description',
		defaultMessage:
			'This is what the files on the server suggest. Nothing is saved until you use it, and nothing on the server is changed.',
	},
	useButton: { id: 'app.ssh-servers.detected.use-button', defaultMessage: 'Use these values' },
	loaderVersion: {
		id: 'app.ssh-servers.detected.loader-version',
		defaultMessage: '{loader} version',
	},
	notFound: { id: 'app.ssh-servers.detected.not-found', defaultMessage: 'Not found' },
	fromManifest: {
		id: 'app.ssh-servers.detected.from-manifest',
		defaultMessage: '{field} from the Monolith data on the server',
	},
	fromVersionJson: {
		id: 'app.ssh-servers.detected.from-version-json',
		defaultMessage: '{field} from {detail}',
	},
	fromLibraryFolder: {
		id: 'app.ssh-servers.detected.from-library-folder',
		defaultMessage: '{field} from the folder {detail}',
	},
	fromLoaderFolder: {
		id: 'app.ssh-servers.detected.from-loader-folder',
		defaultMessage: '{field} from the folder {detail}',
	},
	fromConfigFile: {
		id: 'app.ssh-servers.detected.from-config-file',
		defaultMessage: '{field} from the file {detail}',
	},
	fromLatestLog: {
		id: 'app.ssh-servers.detected.from-latest-log',
		defaultMessage: '{field} from the log of the last start: {detail}',
	},
	fromJarName: {
		id: 'app.ssh-servers.detected.from-jar-name',
		defaultMessage: '{field} from the name of {detail}',
	},
	fieldLoader: { id: 'app.ssh-servers.detected.field-loader', defaultMessage: 'Platform' },
	fieldGameVersion: {
		id: 'app.ssh-servers.detected.field-game-version',
		defaultMessage: 'Game version',
	},
	fieldLoaderVersion: {
		id: 'app.ssh-servers.detected.field-loader-version',
		defaultMessage: 'Loader version',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const detected = ref<SshDetectedInstallation>()

const rows = computed(() => {
	const value = detected.value
	if (!value) return []
	const missing = formatMessage(messages.notFound)
	const loaderName = value.loader ? formatLoaderLabel(value.loader) : null
	const list = [
		{
			label: formatMessage(commonMessages.platformLabel),
			value: loaderName ?? missing,
		},
		{
			label: formatMessage(commonMessages.gameVersionLabel),
			value: value.game_version ?? missing,
		},
	]
	if (value.loader && platformHasLoaderVersion(value.loader)) {
		list.push({
			label: formatMessage(messages.loaderVersion, { loader: loaderName ?? '' }),
			value: value.loader_version ?? missing,
		})
	}
	return list
})

function describeEvidence(item: SshDetectionEvidence) {
	const field = formatMessage(
		item.field === 'loader'
			? messages.fieldLoader
			: item.field === 'game_version'
				? messages.fieldGameVersion
				: messages.fieldLoaderVersion,
	)
	const message = {
		manifest: messages.fromManifest,
		jar_version_json: messages.fromVersionJson,
		library_folder: messages.fromLibraryFolder,
		loader_folder: messages.fromLoaderFolder,
		config_file: messages.fromConfigFile,
		latest_log: messages.fromLatestLog,
		jar_name: messages.fromJarName,
	}[item.source]
	return formatMessage(message, { field, detail: item.detail })
}

function show(value: SshDetectedInstallation) {
	detected.value = value
	modal.value?.show()
}

function accept() {
	if (!detected.value) return
	const value = detected.value
	modal.value?.hide()
	emit('accept', value)
}

defineExpose({ show })
</script>
