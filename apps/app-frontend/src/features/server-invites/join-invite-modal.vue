<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header, { server: preview?.server_name ?? '' })"
		max-width="640px"
		width="640px"
	>
		<div v-if="preview" class="flex flex-col gap-4">
			<p class="m-0 leading-6 text-primary">
				{{ formatMessage(messages.intro, { address: preview.address }) }}
			</p>

			<div class="flex flex-wrap gap-x-6 gap-y-1 text-sm text-primary">
				<span>
					{{ formatMessage(messages.minecraft, { version: preview.game_version ?? '' }) }}
				</span>
				<span v-if="preview.loader">
					{{
						formatMessage(messages.loader, {
							loader: preview.loader,
							version: preview.loader_version ?? '',
						})
					}}
				</span>
			</div>

			<div class="max-h-[280px] overflow-y-auto rounded-2xl">
				<Table :columns="columns" :data="rows" row-key="id" class="shadow-sm">
					<template #cell-name="{ value }">
						<span class="block truncate" :title="String(value)">{{ value }}</span>
					</template>
					<template #cell-hash="{ value }">
						<span class="block truncate font-mono text-xs" :title="String(value)">
							{{ String(value).slice(0, 16) }}
						</span>
					</template>
				</Table>
			</div>

			<CustomFiles :files="preview.files" />
			<template v-if="preview.manual.length > 0">
				<p class="m-0 text-sm font-medium text-orange">
					{{ formatMessage(messages.manual, { count: preview.manual.length }) }}
				</p>
				<ul class="m-0 flex list-none flex-col gap-1 p-0 text-sm">
					<li v-for="item in preview.manual" :key="item.path" class="truncate">
						<a
							v-if="item.page_url"
							class="text-link"
							:href="item.page_url"
							target="_blank"
							rel="noopener noreferrer"
						>
							{{ item.name }}
						</a>
						<span v-else>{{ item.name }}</span>
					</li>
				</ul>
			</template>
			<p v-if="hasEmbedded" class="m-0 font-medium leading-6 text-orange">
				{{ formatMessage(messages.embeddedWarning) }}
			</p>
		</div>

		<template #actions>
			<div class="flex justify-end gap-2">
				<Button @click="modal?.hide()">
					<XIcon />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button type="colored" color="brand" @click="confirm">
					<PlusIcon />
					{{ formatMessage(messages.join) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>

<script setup lang="ts">
import { PlusIcon, XIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	defineMessages,
	NewModal,
	Table,
	type TableColumn,
	useVIntl,
} from '@modrinth/ui'
import { computed, ref, useTemplateRef } from 'vue'

import type { InvitePreview } from '@/platform/app-lib/server-invites/types'

import CustomFiles from './custom-files.vue'

const { formatMessage } = useVIntl()
const modal = useTemplateRef('modal')
const preview = ref<InvitePreview>()
let onConfirm: (() => Promise<void>) | undefined

const messages = defineMessages({
	header: { id: 'server-invites.join.header', defaultMessage: 'Join {server}' },
	intro: {
		id: 'server-invites.join.intro',
		defaultMessage:
			'This creates an instance with the content below and adds {address} to its server list.',
	},
	minecraft: { id: 'server-invites.join.minecraft', defaultMessage: 'Minecraft {version}' },
	loader: { id: 'server-invites.join.loader', defaultMessage: '{loader} {version}' },
	fileColumn: { id: 'server-invites.join.column.file', defaultMessage: 'File' },
	sourceColumn: { id: 'server-invites.join.column.source', defaultMessage: 'Source' },
	hashColumn: { id: 'server-invites.join.column.hash', defaultMessage: 'SHA-512' },
	included: { id: 'server-invites.join.included', defaultMessage: 'Included in the invite' },
	manual: {
		id: 'server-invites.join.manual',
		defaultMessage:
			'{count, plural, one {# CurseForge file has to} other {# CurseForge files have to}} be downloaded by hand, because its author does not allow downloads from elsewhere:',
	},
	embeddedWarning: {
		id: 'server-invites.join.embedded-warning',
		defaultMessage:
			'Files included in an invite are not reviewed. Only join servers whose owner you trust.',
	},
	join: { id: 'server-invites.join.confirm', defaultMessage: 'Join server' },
})

type Column = 'name' | 'source' | 'hash'

const columns = computed<TableColumn<Column>[]>(() => [
	{ key: 'name', label: formatMessage(messages.fileColumn), cellClass: '!h-12' },
	{ key: 'source', label: formatMessage(messages.sourceColumn), cellClass: '!h-12' },
	{ key: 'hash', label: formatMessage(messages.hashColumn), cellClass: '!h-12' },
])

const rows = computed(() =>
	(preview.value?.files ?? []).map((file) => ({
		id: file.path,
		name: file.path,
		source: file.host ?? formatMessage(messages.included),
		hash: file.sha512,
	})),
)
const hasEmbedded = computed(() => preview.value?.files.some((file) => file.embedded) ?? false)

function show(next: InvitePreview, confirmed: () => Promise<void>) {
	preview.value = next
	onConfirm = confirmed
	modal.value?.show()
}

async function confirm() {
	const run = onConfirm
	onConfirm = undefined
	modal.value?.hide()
	await run?.()
}

defineExpose({ show })
</script>
