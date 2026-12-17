<template>
	<li
		v-tooltip="selectDisabledTooltip"
		:role="editing ? undefined : 'button'"
		:class="[containerClasses, isDragSource ? 'opacity-50' : '']"
		:tabindex="editing ? undefined : 0"
		:data-file-path="path"
		:data-file-type="type"
		@click="selectItem"
		@contextmenu="openContextMenu"
		@keydown="(e) => !editing && e.key === 'Enter' && selectItem()"
		@mouseenter="handleMouseEnter"
		@pointerdown="handlePointerDown"
	>
		<div
			class="pointer-events-none flex min-w-0 flex-[2.5_1_0%] items-center gap-3"
			:class="editing ? '' : 'truncate'"
		>
			<Checkbox
				class="pointer-events-auto"
				:class="isNew ? 'invisible' : ''"
				:model-value="selected"
				:indeterminate="indeterminate"
				:disabled="isNew || selectDisabled"
				@click.stop
				@update:model-value="emit('toggle-select')"
			/>
			<div class="pointer-events-none flex size-5 shrink-0 items-center justify-center">
				<component
					:is="iconComponent"
					class="size-5 group-hover:text-contrast group-focus:text-contrast"
				/>
			</div>
			<FileNameEditor
				v-if="editing"
				:initial-name="name"
				:type="type"
				:error="editError"
				:pending="editPending"
				@submit="(value) => emit('edit-submit', value)"
				@cancel="emit('edit-cancel')"
				@input="emit('edit-input')"
			/>
			<div v-else class="pointer-events-none flex flex-col truncate">
				<span
					class="pointer-events-none truncate group-hover:text-contrast group-focus:text-contrast"
				>
					{{ name }}
				</span>
			</div>
			<div
				v-if="$slots.meta && !editing"
				class="pointer-events-auto flex shrink-0 items-center gap-1.5"
			>
				<slot name="meta" />
			</div>
		</div>
		<span
			class="hidden min-w-[100px] flex-[0.5_1_0%] text-nowrap text-sm text-secondary @[640px]:block"
		>
			{{ isNew ? '' : formattedSize }}
		</span>
		<span
			v-if="!hideDates"
			class="hidden min-w-[160px] flex-[0.6_1_0%] @[900px]:ml-8 text-nowrap text-sm text-secondary @[900px]:block"
		>
			{{ isNew ? '' : formattedCreationDate }}
		</span>
		<span
			v-if="!hideDates"
			class="hidden min-w-[160px] flex-[0.6_1_0%] @[900px]:ml-8 text-nowrap text-sm text-secondary @[500px]:block"
		>
			{{ isNew ? '' : formattedModifiedDate }}
		</span>
		<div
			v-if="!hideActions"
			class="grid min-w-[51px] shrink-0 items-center justify-items-end @[900px]:ml-8"
		>
			<span aria-hidden="true" class="invisible col-start-1 row-start-1 text-nowrap font-semibold">
				{{ formatMessage(commonMessages.actionsLabel) }}
			</span>
			<div
				v-if="!isNew"
				class="col-start-1 row-start-1 flex justify-end"
				@click.stop
				@contextmenu.stop
				@keydown.stop
				@pointerdown.stop
			>
				<TeleportOverflowMenu
					type="quiet"
					:label="formatMessage(commonMessages.actionsLabel)"
					:options="menuOptions"
				>
					<MoreHorizontalIcon class="h-5 w-5 bg-transparent" />
				</TeleportOverflowMenu>
			</div>
		</div>
	</li>
</template>

<script setup lang="ts">
import {
	BoxIcon,
	BracesIcon,
	ClipboardCopyIcon,
	DownloadIcon,
	EditIcon,
	FolderArchiveIcon,
	FolderCogIcon,
	FolderOpenIcon,
	GlassesIcon,
	GlobeIcon,
	MoreHorizontalIcon,
	PackageOpenIcon,
	PaintbrushIcon,
	RightArrowIcon,
	TrashIcon,
} from '@modrinth/assets'
import { computed, ref } from 'vue'

import type { ButtonMenuOption } from '#ui/components/base/buttons'
import { TeleportOverflowMenu } from '#ui/components/base/buttons'
import Checkbox from '#ui/components/base/Checkbox.vue'
import { useFormatBytes } from '#ui/composables'
import { useFormatDateTime } from '#ui/composables/format-date-time'
import { defineMessages, useVIntl } from '#ui/composables/i18n'
import { injectNotificationManager } from '#ui/providers/web-notifications'
import { getFileExtensionIcon } from '#ui/utils/auto-icons'
import { commonMessages } from '#ui/utils/common-messages'
import { canOpenInFileEditor, getFileExtension } from '#ui/utils/file-extensions'

import {
	fileDragActive,
	fileDragData,
	fileDragTarget,
	startFileDrag,
	wasRecentDrag,
} from '../composables/file-drag-state'
import { injectFileManager } from '../providers/file-manager'
import type { FileItem } from '../types'
import { joinDisplayPath } from '../utils'
import FileNameEditor from './FileNameEditor.vue'

const { formatMessage } = useVIntl()
const { addNotification } = injectNotificationManager()
const ctx = injectFileManager(null)

const messages = defineMessages({
	itemCount: {
		id: 'files.row.item-count',
		defaultMessage: '{count, plural, one {# item} other {# items}}',
	},
	createZip: {
		id: 'files.row.create-zip',
		defaultMessage: 'Create ZIP',
	},
})

const props = defineProps<
	FileItem & {
		index: number
		isLast: boolean
		selected: boolean
		writeDisabled?: boolean
		writeDisabledTooltip?: string
		/** Shows a name input in place of the name. */
		editing?: boolean
		/** The row is a placeholder for an item that does not exist yet: no actions, dates or size. */
		isNew?: boolean
		editError?: string
		editPending?: boolean
		hideActions?: boolean
		hideDates?: boolean
		disableDrag?: boolean
		indeterminate?: boolean
		selectDisabled?: boolean
		selectDisabledTooltip?: string
	}
>()

const emit = defineEmits<{
	(
		e:
			| 'rename'
			| 'move'
			| 'download'
			| 'zip'
			| 'delete'
			| 'edit'
			| 'extract'
			| 'hover'
			| 'navigate',
		item: Pick<FileItem, 'name' | 'type' | 'path'>,
	): void
	(
		e: 'moveDirectTo',
		item: Pick<FileItem, 'name' | 'type' | 'path'> & { destination: string },
	): void
	(e: 'contextmenu', event: MouseEvent, options: ButtonMenuOption[]): void
	(e: 'toggle-select' | 'edit-cancel' | 'edit-input'): void
	(e: 'edit-submit', name: string): void
}>()

const isDropTarget = computed(
	() => fileDragActive.value && fileDragTarget.value === props.path && props.type === 'directory',
)
const isDragSource = computed(() => fileDragActive.value && fileDragData.value?.path === props.path)

const formatDateTime = useFormatDateTime({
	year: '2-digit',
	month: '2-digit',
	day: '2-digit',
	hour: 'numeric',
	minute: 'numeric',
})
const formatBytes = useFormatBytes()

const containerClasses = computed(() => {
	const dropTarget = isDropTarget.value
	return [
		'group m-0 flex w-full items-center justify-between gap-4 overflow-hidden border-0 border-t border-solid border-surface-4 pl-3 pr-4 py-3 focus:!outline-none',
		dropTarget
			? '!bg-brand-highlight'
			: props.editing || props.selected
				? 'bg-surface-2.5'
				: props.index % 2 === 0
					? 'bg-surface-2'
					: 'bg-surface-1.5',
		props.isLast ? 'rounded-b-[20px]' : '',
		props.editing
			? 'cursor-default'
			: isEditableFile.value || props.type === 'directory'
				? 'cursor-pointer hover:bg-surface-2.5'
				: '',
		props.editing ? '' : 'select-none',
		'transition-colors duration-100 focus:!outline-none',
	]
})

const fileExtension = computed(() => getFileExtension(props.name))

const canExtract = computed(() => fileExtension.value === 'zip' && !!ctx?.extractFile)

function getFullPath() {
	return joinDisplayPath(ctx?.basePath?.value, props.path)
}

const menuOptions = computed<ButtonMenuOption[]>(() => {
	const item = { name: props.name, type: props.type, path: props.path }
	const wd = props.writeDisabled
	const wdTooltip = props.writeDisabledTooltip
	return [
		{
			id: 'copy-filename',
			label: formatMessage(commonMessages.copyFilenameButton),
			icon: ClipboardCopyIcon,
			action: () => {
				navigator.clipboard.writeText(props.name)
				addNotification({
					title: formatMessage(commonMessages.copiedFilenameLabel),
					type: 'success',
				})
			},
		},
		{
			id: 'copy-full-path',
			label: formatMessage(commonMessages.copyFullPathButton),
			icon: ClipboardCopyIcon,
			action: () => {
				navigator.clipboard.writeText(getFullPath())
				addNotification({ title: formatMessage(commonMessages.copiedPathLabel), type: 'success' })
			},
		},
		{
			id: 'open-in-folder',
			label: formatMessage(commonMessages.openInFolderButton),
			icon: FolderOpenIcon,
			shown: !!ctx?.openInFolder,
			action: () => ctx?.openInFolder?.(getFullPath()),
		},
		{ type: 'divider' },
		{
			id: 'extract',
			label: formatMessage(commonMessages.extractButton),
			icon: PackageOpenIcon,
			shown: canExtract.value,
			disabled: wd,
			tooltip: wd ? wdTooltip : undefined,
			action: () => emit('extract', item),
		},
		{ type: 'divider', shown: canExtract.value },
		{
			id: 'zip',
			label: formatMessage(messages.createZip),
			icon: FolderArchiveIcon,
			shown: props.type === 'directory' && !!ctx?.zipFolder,
			disabled: wd,
			tooltip: wd ? wdTooltip : undefined,
			action: () => emit('zip', item),
		},
		{ type: 'divider', shown: props.type === 'directory' && !!ctx?.zipFolder },
		{
			id: 'rename',
			label: formatMessage(commonMessages.renameButton),
			icon: EditIcon,
			disabled: wd,
			tooltip: wd ? wdTooltip : undefined,
			action: () => emit('rename', item),
		},
		{
			id: 'move',
			label: formatMessage(commonMessages.moveButton),
			icon: RightArrowIcon,
			disabled: wd,
			tooltip: wd ? wdTooltip : undefined,
			action: () => emit('move', item),
		},
		{
			id: 'download',
			label: ctx?.downloadButtonLabel ?? formatMessage(commonMessages.downloadButton),
			icon: DownloadIcon,
			action: () => emit('download', item),
			shown: props.type !== 'directory' || !!ctx?.downloadFolder,
		},
		{
			id: 'delete',
			label: formatMessage(commonMessages.deleteLabel),
			icon: TrashIcon,
			disabled: wd,
			tooltip: wd ? wdTooltip : undefined,
			action: () => emit('delete', item),
			tone: 'red',
		},
	]
})

const iconComponent = computed(() => {
	if (props.type === 'directory') {
		if (props.name === 'config') return FolderCogIcon
		if (props.name === 'world' || props.name === 'saves') return GlobeIcon
		if (props.name === 'mods') return BoxIcon
		if (props.name === 'resourcepacks') return PaintbrushIcon
		if (props.name === 'shaderpacks') return GlassesIcon
		if (props.name === 'datapacks') return BracesIcon
		return FolderOpenIcon
	}

	return getFileExtensionIcon(fileExtension.value)
})

const formattedModifiedDate = computed(() => {
	const date = new Date(props.modified * 1000)
	return formatDateTime(date)
})

const formattedCreationDate = computed(() => {
	const date = new Date(props.created * 1000)
	return formatDateTime(date)
})

const isEditableFile = computed(() => {
	if (props.type === 'file') {
		return canOpenInFileEditor(props.name)
	}
	return false
})

const formattedSize = computed(() => {
	if (props.type === 'directory') {
		if (ctx?.hideFolderItemCount) return ''
		return formatMessage(messages.itemCount, { count: props.count ?? 0 })
	}

	if (props.size == null) return ''
	return formatBytes(props.size)
})

function openContextMenu(event: MouseEvent) {
	if (props.editing || props.hideActions) return
	event.preventDefault()
	emit('contextmenu', event, menuOptions.value)
}

function handleMouseEnter() {
	if (props.editing) return
	emit('hover', { name: props.name, type: props.type, path: props.path })
}

const isNavigating = ref(false)

function selectItem() {
	if (props.editing || isNavigating.value || wasRecentDrag()) return
	isNavigating.value = true

	const item = { name: props.name, type: props.type, path: props.path }
	if (props.type === 'directory') {
		emit('navigate', item)
	} else if (props.type === 'file' && isEditableFile.value) {
		emit('edit', item)
	}

	setTimeout(() => {
		isNavigating.value = false
	}, 500)
}

function handlePointerDown(e: PointerEvent) {
	if (props.editing || props.disableDrag || e.button !== 0) return
	startFileDrag(
		{ name: props.name, type: props.type, path: props.path },
		e,
		(source, destination) => {
			emit('moveDirectTo', {
				name: source.name,
				type: source.type as FileItem['type'],
				path: source.path,
				destination,
			})
		},
	)
}
</script>
