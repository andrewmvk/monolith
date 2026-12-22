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

			<div class="flex flex-col gap-3 rounded-xl bg-surface-3 p-4">
				<div v-if="preview.modpack" class="flex flex-col gap-0.5">
					<span class="text-sm text-secondary">{{ formatMessage(messages.modpack) }}</span>
					<span class="font-semibold text-contrast">
						{{ preview.modpack.name }}
						<span class="font-normal text-secondary">
							{{ formatMessage(messages.from, { source: sourceName }) }}
						</span>
					</span>
				</div>
				<div class="flex flex-col gap-1">
					<span class="text-sm text-secondary">
						{{ formatMessage(preview.modpack ? messages.changes : messages.included) }}
					</span>
					<ul v-if="lines.length > 0" class="m-0 flex list-none flex-col gap-0.5 p-0 text-primary">
						<li v-for="line in lines" :key="line">{{ line }}</li>
					</ul>
					<span v-else class="text-primary">{{ formatMessage(messages.nothing) }}</span>
				</div>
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
	type MessageDescriptor,
	NewModal,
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
	modpack: { id: 'server-invites.join.modpack', defaultMessage: 'Modpack' },
	from: { id: 'server-invites.join.from', defaultMessage: 'from {source}' },
	changes: { id: 'server-invites.join.changes', defaultMessage: 'Changes on top of the modpack' },
	included: { id: 'server-invites.join.included', defaultMessage: 'Included in the invite' },
	nothing: { id: 'server-invites.join.nothing', defaultMessage: 'No changes' },
	mods: {
		id: 'server-invites.join.mods',
		defaultMessage: '{count, plural, one {# mod} other {# mods}}',
	},
	resourcePacks: {
		id: 'server-invites.join.resource-packs',
		defaultMessage: '{count, plural, one {# resource pack} other {# resource packs}}',
	},
	shaders: {
		id: 'server-invites.join.shaders',
		defaultMessage: '{count, plural, one {# shader pack} other {# shader packs}}',
	},
	datapacks: {
		id: 'server-invites.join.datapacks',
		defaultMessage: '{count, plural, one {# data pack} other {# data packs}}',
	},
	configFiles: {
		id: 'server-invites.join.config-files',
		defaultMessage: '{count, plural, one {# config file} other {# config files}}',
	},
	otherFiles: {
		id: 'server-invites.join.other-files',
		defaultMessage: '{count, plural, one {# other file} other {# other files}}',
	},
	removed: {
		id: 'server-invites.join.removed',
		defaultMessage: '{count, plural, one {# modpack file removed} other {# modpack files removed}}',
	},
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

const sourceName = computed(() =>
	preview.value?.modpack?.source === 'curseforge' ? 'CurseForge' : 'Modrinth',
)

const lines = computed(() => {
	const summary = preview.value?.summary
	if (!summary) return []
	const counts: [number, MessageDescriptor][] = [
		[summary.mods, messages.mods],
		[summary.resource_packs, messages.resourcePacks],
		[summary.shaders, messages.shaders],
		[summary.datapacks, messages.datapacks],
		[summary.config_files, messages.configFiles],
		[summary.other_files, messages.otherFiles],
		[summary.removed, messages.removed],
	]
	return counts
		.filter(([count]) => count > 0)
		.map(([count, message]) => formatMessage(message, { count }))
})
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
