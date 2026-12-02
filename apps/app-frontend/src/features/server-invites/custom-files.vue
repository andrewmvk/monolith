<template>
	<Accordion
		v-if="customFiles.length > 0"
		class="w-full px-6"
		button-class="flex w-full cursor-pointer items-center border-none bg-transparent p-0"
	>
		<template #title>
			<span class="text-sm text-primary">
				{{ formatMessage(messages.title, { count: customFiles.length }) }}
			</span>
		</template>
		<ul
			role="list"
			class="@container m-0 mt-2 flex max-h-[240px] list-none flex-col overflow-y-auto rounded-2xl border border-solid border-surface-5 bg-surface-2 p-0"
		>
			<li
				v-for="row in rows"
				:key="row.id"
				class="flex min-h-14 items-center gap-3 border-0 border-t border-solid border-surface-5 px-4 py-2.5 first:border-t-0"
			>
				<FileIcon class="size-5 shrink-0 text-secondary" aria-hidden="true" />
				<div v-tooltip="row.path" class="flex min-w-0 flex-1 flex-col gap-0.5">
					<span class="line-clamp-2 text-sm font-medium text-contrast [overflow-wrap:anywhere]">
						{{ row.name }}
					</span>
					<span class="truncate text-xs text-secondary">{{ row.reason }}</span>
				</div>
				<span class="hidden shrink-0 text-xs tabular-nums text-secondary @[400px]:block">
					{{ row.size }}
				</span>
			</li>
		</ul>
	</Accordion>
</template>

<script setup lang="ts">
import { FileIcon } from '@modrinth/assets'
import { Accordion, defineMessages, useFormatBytes, useVIntl } from '@modrinth/ui'
import { computed } from 'vue'

import type { InviteFile } from '@/platform/app-lib/server-invites/types'

const props = defineProps<{
	/** Every file of the invite, of which the ones it carries itself are shown. */
	files: InviteFile[]
}>()

const { formatMessage } = useVIntl()
const formatBytes = useFormatBytes()

const messages = defineMessages({
	title: {
		id: 'server-invites.custom-files.title',
		defaultMessage:
			'{count, plural, one {# custom file is} other {# custom files are}} not changed by this update',
	},
	reasonConfig: {
		id: 'server-invites.custom-files.reason.config',
		defaultMessage: 'Configuration file',
	},
	reasonContent: {
		id: 'server-invites.custom-files.reason.content',
		defaultMessage: 'Not found on Modrinth or CurseForge',
	},
	reasonOther: { id: 'server-invites.custom-files.reason.other', defaultMessage: 'Other file' },
})

const CONFIG_ROOTS = ['config', 'defaultconfigs', 'kubejs']

function reasonOf(file: InviteFile) {
	if (file.kind) return messages.reasonContent
	return CONFIG_ROOTS.includes(file.path.split('/')[0])
		? messages.reasonConfig
		: messages.reasonOther
}

const customFiles = computed(() => props.files.filter((file) => file.embedded))
const rows = computed(() =>
	customFiles.value.map((file) => ({
		id: file.path,
		path: file.path,
		name: file.file_name,
		size: formatBytes(file.size),
		reason: formatMessage(reasonOf(file)),
	})),
)
</script>
