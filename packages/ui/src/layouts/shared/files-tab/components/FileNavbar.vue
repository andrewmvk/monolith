<template>
	<header
		class="@container flex select-none flex-col gap-4"
		:aria-label="formatMessage(messages.fileNavigation)"
	>
		<div v-if="!isEditing" class="flex items-center gap-2 @[800px]:hidden">
			<Input
				:model-value="searchQuery"
				:icon="SearchIcon"
				type="search"
				name="search"
				autocomplete="off"
				:placeholder="formatMessage(messages.searchFiles)"
				size="medium"
				wrapper-class="flex-1 min-w-0"
				@update:model-value="$emit('update:searchQuery', $event)"
			/>
		</div>
		<div class="flex items-center justify-between gap-2">
			<FileBreadcrumbs
				:breadcrumbs="breadcrumbs"
				:is-editing="isEditing"
				:editing-file-name="editingFileName"
				@navigate="$emit('navigate', $event)"
				@navigate-home="$emit('navigateHome')"
				@prefetch-home="$emit('prefetchHome')"
			/>

			<div v-if="!isEditing" class="flex flex-shrink-0 items-center gap-2">
				<Input
					id="search-folder"
					:model-value="searchQuery"
					:icon="SearchIcon"
					type="search"
					name="search"
					autocomplete="off"
					:placeholder="formatMessage(messages.searchFiles)"
					class="hidden @[800px]:inline-flex"
					size="medium"
					wrapper-class="w-full sm:w-[280px]"
					@update:model-value="$emit('update:searchQuery', $event)"
				/>

				<Button
					v-if="showRefreshButton"
					type="outlined"
					native-type="button"
					size="lg"
					:disabled="refreshing"
					@click="handleRefresh"
				>
					<RefreshCwIcon
						aria-hidden="true"
						class="h-5 w-5 transition-transform"
						:class="refreshing ? 'animate-spin' : ''"
					/>
					{{ formatMessage(commonMessages.refreshButton) }}
				</Button>

				<TeleportOverflowMenu
					type="outlined"
					:label="formatMessage(messages.createNew)"
					:disabled="disabled"
					:tooltip="disabled ? disabledTooltip : undefined"
					size="lg"
					class="justify-center gap-2 !w-auto !px-2.5 !rounded-xl"
					:options="[
						{
							id: 'file',
							label: formatMessage(messages.newFile),
							action: () => $emit('create', 'file'),
						},
						{
							id: 'directory',
							label: formatMessage(messages.newFolder),
							action: () => $emit('create', 'directory'),
						},
						{
							id: 'upload',
							label: formatMessage(messages.uploadFile),
							action: () => $emit('upload'),
						},
						{
							id: 'upload-folder',
							label: formatMessage(messages.uploadFolder),
							shown: showUploadFolder ?? false,
							action: () => $emit('uploadFolder'),
						},
						{ type: 'divider', shown: showInstallFromUrl ?? false },
						{
							id: 'upload-zip',
							label: formatMessage(messages.uploadFromZip),
							shown: false,
							action: () => $emit('uploadZip'),
						},
						{
							id: 'install-from-url',
							label: formatMessage(messages.uploadFromZipUrl),
							shown: showInstallFromUrl ?? false,
							action: () => $emit('unzipFromUrl'),
						},
					]"
				>
					<PlusIcon aria-hidden="true" class="h-5 w-5" />
					<DropdownIcon aria-hidden="true" class="h-5 w-5" />
					<template #file>
						<BoxIcon aria-hidden="true" /> {{ formatMessage(messages.newFile) }}
					</template>
					<template #directory>
						<FolderOpenIcon aria-hidden="true" /> {{ formatMessage(messages.newFolder) }}
					</template>
					<template #upload>
						<UploadIcon aria-hidden="true" /> {{ formatMessage(messages.uploadFile) }}
					</template>
					<template #upload-folder>
						<UploadIcon aria-hidden="true" /> {{ formatMessage(messages.uploadFolder) }}
					</template>
					<template #upload-zip>
						<FileArchiveIcon aria-hidden="true" /> {{ formatMessage(messages.uploadFromZip) }}
					</template>
					<template #install-from-url>
						<LinkIcon aria-hidden="true" /> {{ formatMessage(messages.uploadFromZipUrl) }}
					</template>
				</TeleportOverflowMenu>
			</div>

			<div v-else-if="!isEditingImage" class="flex gap-2">
				<IconButton
					v-if="isLogFile"
					v-tooltip="formatMessage(messages.shareToMclogs)"
					type="quiet"
					:label="formatMessage(messages.shareToMclogs)"
					@click="$emit('share')"
				>
					<ShareIcon />
				</IconButton>
				<IconButton
					v-tooltip="formatMessage(messages.findInFile)"
					:type="isEditorFindOpen ? 'colored' : 'quiet'"
					:color="isEditorFindOpen ? 'brand' : undefined"
					:label="formatMessage(messages.findInFile)"
					:aria-pressed="isEditorFindOpen"
					@click="$emit('find')"
				>
					<SearchIcon />
				</IconButton>
			</div>
		</div>
	</header>
</template>

<script setup lang="ts">
import {
	BoxIcon,
	DropdownIcon,
	FileArchiveIcon,
	FolderOpenIcon,
	LinkIcon,
	PlusIcon,
	RefreshCwIcon,
	SearchIcon,
	ShareIcon,
	UploadIcon,
} from '@modrinth/assets'
import { computed, ref } from 'vue'

import { Button, IconButton, TeleportOverflowMenu } from '#ui/components/base/buttons'
import Input from '#ui/components/base/inputs/Input.vue'
import { defineMessages, useVIntl } from '#ui/composables/i18n'
import { commonMessages } from '#ui/utils/common-messages'

import FileBreadcrumbs from './FileBreadcrumbs.vue'

const { formatMessage } = useVIntl()

const messages = defineMessages({
	fileNavigation: {
		id: 'files.navbar.file-navigation',
		defaultMessage: 'File navigation',
	},
	searchFiles: {
		id: 'files.navbar.search-files',
		defaultMessage: 'Search files',
	},
	createNew: {
		id: 'files.navbar.create-new',
		defaultMessage: 'Create new...',
	},
	newFile: {
		id: 'files.navbar.new-file',
		defaultMessage: 'New file',
	},
	newFolder: {
		id: 'files.navbar.new-folder',
		defaultMessage: 'New folder',
	},
	uploadFile: {
		id: 'files.navbar.upload-file',
		defaultMessage: 'Upload file',
	},
	uploadFolder: {
		id: 'files.navbar.upload-folder',
		defaultMessage: 'Upload folder',
	},
	uploadFromZip: {
		id: 'files.navbar.upload-from-zip',
		defaultMessage: 'Upload from .zip file',
	},
	uploadFromZipUrl: {
		id: 'files.navbar.upload-from-zip-url',
		defaultMessage: 'Upload from .zip URL',
	},
	shareToMclogs: {
		id: 'files.navbar.share-to-mclogs',
		defaultMessage: 'Share to mclo.gs',
	},
	findInFile: {
		id: 'files.navbar.find-in-file',
		defaultMessage: 'Find in file',
	},
})

const props = defineProps<{
	breadcrumbs: string[]
	isEditing: boolean
	editingFileName?: string
	editingFilePath?: string
	isEditingImage?: boolean
	isEditorFindOpen?: boolean
	searchQuery: string
	showRefreshButton?: boolean
	showInstallFromUrl?: boolean
	showUploadFolder?: boolean
	baseId: string
	disabled?: boolean
	disabledTooltip?: string
}>()

const emit = defineEmits<{
	navigate: [index: number]
	navigateHome: []
	prefetchHome: []
	'update:searchQuery': [value: string]
	create: [type: 'file' | 'directory']
	upload: []
	uploadFolder: []
	uploadZip: []
	unzipFromUrl: []
	refresh: []
	share: []
	find: []
}>()

const refreshing = ref(false)

function handleRefresh() {
	emit('refresh')
	refreshing.value = true
	setTimeout(() => {
		refreshing.value = false
	}, 1000)
}

const isLogFile = computed(() => {
	return (
		props.editingFilePath?.startsWith('logs') ||
		props.editingFilePath?.startsWith('crash-reports') ||
		props.editingFilePath?.endsWith('.log')
	)
})
</script>
