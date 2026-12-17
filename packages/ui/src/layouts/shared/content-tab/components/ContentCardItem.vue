<script setup lang="ts">
import {
	ArrowLeftRightIcon,
	DownloadIcon,
	Link2Icon,
	LockIcon,
	MoreVerticalIcon,
	SpinnerIcon,
	TrashExclamationIcon,
	TrashIcon,
	TriangleAlertIcon,
	UploadIcon,
} from '@modrinth/assets'
import { computed, getCurrentInstance, nextTick, ref } from 'vue'
import type { RouteLocationRaw } from 'vue-router'

import AutoLink from '#ui/components/base/AutoLink.vue'
import Avatar from '#ui/components/base/Avatar.vue'
import BulletDivider from '#ui/components/base/BulletDivider.vue'
import type { ButtonMenuOption } from '#ui/components/base/buttons'
import { IconButton, TeleportOverflowMenu } from '#ui/components/base/buttons'
import Checkbox from '#ui/components/base/Checkbox.vue'
import ProgressSpinner from '#ui/components/base/ProgressSpinner.vue'
import Toggle from '#ui/components/base/Toggle.vue'
import { defineMessages, useVIntl } from '#ui/composables/i18n'
import { PROJECT_TYPE_ICONS } from '#ui/utils/auto-icons'
import { commonMessages, getProjectTypeTitleMessage } from '#ui/utils/common-messages'
import { truncatedTooltip } from '#ui/utils/truncate'

import { useShiftHeld } from '../composables/shift-held'
import type {
	ClientWarningType,
	ContentCardEmbeddedIcon,
	ContentCardProject,
	ContentCardVersion,
	ContentEnabledForState,
	ContentOwner,
	ContentSide,
	ContentSource,
} from '../types'
import ContentCardItemIcon from './ContentCardItemIcon.vue'
import ContentEnabledFor from './ContentEnabledFor.vue'

const { formatMessage } = useVIntl()

const messages = defineMessages({
	selectProject: {
		id: 'content.card.select-project',
		defaultMessage: 'Select {project}',
	},
	uploaded: {
		id: 'content.card.uploaded-file',
		defaultMessage: 'Uploaded file',
	},
	externalFile: {
		id: 'content.card.external-file',
		defaultMessage: 'External file',
	},
	overrideFile: {
		id: 'content.card.override-file',
		defaultMessage: 'Override file',
	},
	frozen: {
		id: 'content.card.frozen',
		defaultMessage: 'This project is locked to its current version until unfrozen.',
	},
	required: {
		id: 'content.card.required',
		defaultMessage: 'Required by the server',
	},
	synced: {
		id: 'content.card.synced',
		defaultMessage: 'Synced across instances',
	},
	syncUpdatePending: {
		id: 'content.card.sync-update-pending',
		defaultMessage:
			'Some synced copies are waiting for changes. An instance may be running, have a frozen or incompatible version, or already contain its own copy.',
	},
})

interface Props {
	project: ContentCardProject
	projectType?: string
	projectLink?: string | RouteLocationRaw
	version?: ContentCardVersion
	showVersion?: boolean
	versionLink?: string | RouteLocationRaw
	owner?: ContentOwner
	source?: ContentSource
	external?: boolean
	externalFile?: boolean
	overrideFile?: boolean
	enabled?: boolean
	locked?: boolean
	required?: boolean
	installing?: boolean
	installProgress?: number | null
	hasUpdate?: boolean
	isClientOnly?: boolean
	clientWarning?: ClientWarningType | null
	synced?: boolean
	syncUpdatePending?: boolean
	hideSwitchVersion?: boolean
	overflowOptions?: ButtonMenuOption[]
	disabled?: boolean
	disabledTooltip?: string | null
	toggleDisabled?: boolean
	toggleDisabledTooltip?: string | null
	hideToggle?: boolean
	showCheckbox?: boolean
	hideDelete?: boolean
	hideActions?: boolean
	inline?: boolean
	tableLayout?: 'wide' | 'compact' | 'stacked' | 'narrow'
	enabledForColumn?: boolean
	enabledFor?: ContentEnabledForState
	embeddedIcon?: ContentCardEmbeddedIcon
}

const props = withDefaults(defineProps<Props>(), {
	projectType: undefined,
	projectLink: undefined,
	version: undefined,
	showVersion: true,
	versionLink: undefined,
	owner: undefined,
	source: undefined,
	external: false,
	externalFile: false,
	overrideFile: false,
	enabled: undefined,
	locked: false,
	required: false,
	installing: false,
	installProgress: undefined,
	hasUpdate: false,
	isClientOnly: false,
	clientWarning: null,
	synced: false,
	syncUpdatePending: false,
	hideSwitchVersion: false,
	overflowOptions: undefined,
	disabled: false,
	disabledTooltip: undefined,
	toggleDisabled: false,
	toggleDisabledTooltip: undefined,
	hideToggle: false,
	showCheckbox: false,
	hideDelete: false,
	hideActions: false,
	inline: false,
	tableLayout: undefined,
	enabledForColumn: false,
	enabledFor: undefined,
	embeddedIcon: undefined,
})

const stacked = computed(() => props.tableLayout === 'stacked' || props.tableLayout === 'narrow')
const separateVersion = computed(() => props.tableLayout === 'wide')

const selected = defineModel<boolean>('selected')

const projectTitle = computed(() => props.project.title.replace(/§[0-9a-fk-orx]/gi, ''))
const projectTypeIcon = computed(() => {
	const type = props.projectType === 'shaderpack' ? 'shader' : props.projectType
	return type && type in PROJECT_TYPE_ICONS
		? PROJECT_TYPE_ICONS[type as keyof typeof PROJECT_TYPE_ICONS]
		: undefined
})
const projectTypeLabel = computed(() =>
	formatMessage(getProjectTypeTitleMessage(props.projectType), { count: 1 }),
)

const emit = defineEmits<{
	'update:enabled': [value: boolean]
	'update:enabled-for': [side: ContentSide, value: boolean]
	select: [value: boolean, event?: MouseEvent]
	delete: [event: MouseEvent]
	update: []
	switchVersion: []
}>()

const instance = getCurrentInstance()
const hasDeleteListener = computed(() => typeof instance?.vnode.props?.onDelete === 'function')
const hasUpdateListener = computed(() => typeof instance?.vnode.props?.onUpdate === 'function')
const hasSwitchVersionListener = computed(
	() => typeof instance?.vnode.props?.onSwitchVersion === 'function',
)

const versionNumberRef = ref<HTMLElement | null>(null)
const compactVersionNumberRef = ref<HTMLElement | null>(null)
const fileNameRef = ref<HTMLElement | null>(null)

const isDisabled = computed(() => props.disabled || props.installing)
const isToggleDisabled = computed(() => isDisabled.value || props.toggleDisabled || props.required)
const syncStatusLabel = computed(() =>
	formatMessage(props.syncUpdatePending ? messages.syncUpdatePending : messages.synced),
)
const toggleTooltip = computed(() => {
	if (!isToggleDisabled.value) return undefined
	if (props.required) return formatMessage(messages.required)
	return props.toggleDisabledTooltip ?? props.disabledTooltip ?? undefined
})
const isContentDisabled = computed(() => props.enabled === false)
const contentDimClass = computed(() => {
	if (isContentDisabled.value && !props.disabled && !props.installing) return 'grayscale opacity-50'
	return props.required ? 'opacity-75' : ''
})

const clientWarningMessage = computed(() => {
	switch (props.clientWarning) {
		case 'retained':
			return commonMessages.clientRetainedWarning
		case 'depends':
			return commonMessages.clientDependsWarning
		default:
			return commonMessages.clientOnlyWarning
	}
})

const overflowMenuActive = ref(false)
const overflowMenu = ref<InstanceType<typeof TeleportOverflowMenu> | null>(null)

/**
 * The overflow menu only mounts once the pointer reaches its button or the button is used, so
 * rows that are scrolled past do not each build a menu that is never opened.
 */
async function openOverflowMenu() {
	overflowMenuActive.value = true
	await nextTick()
	await overflowMenu.value?.open()
}

const shiftHeld = useShiftHeld()
const deleteHovered = ref(false)
const deleteLabel = computed(() => {
	if (isDisabled.value && props.disabledTooltip) return props.disabledTooltip
	return formatMessage(
		deleteHovered.value && shiftHeld.value
			? commonMessages.deleteImmediatelyLabel
			: commonMessages.deleteLabel,
	)
})
const updateLabel = computed(() =>
	isDisabled.value && props.disabledTooltip
		? props.disabledTooltip
		: formatMessage(commonMessages.updateAvailableLabel),
)
const switchVersionLabel = computed(() =>
	isDisabled.value && props.disabledTooltip
		? props.disabledTooltip
		: formatMessage(commonMessages.switchVersionButton),
)
const installTooltip = computed(() => {
	if (!props.installing) return undefined
	if (props.installProgress == null) return formatMessage(commonMessages.installingLabel)
	return `${formatMessage(commonMessages.installingLabel)} (${Math.round(props.installProgress)}%)`
})
</script>

<template>
	<div
		role="row"
		class="items-center"
		:class="[
			tableLayout
				? [
						'grid h-[var(--content-row-height)] grid-cols-[var(--content-columns)] gap-x-4 px-3',
						stacked ? 'gap-y-2 py-3' : '',
					]
				: ['flex justify-between', inline ? 'gap-3' : 'h-[74px] gap-4 px-3'],
			{ 'opacity-50 grayscale': disabled && !installing, 'opacity-50': installing },
		]"
	>
		<div
			class="flex min-w-0 items-center gap-4"
			:class="tableLayout ? { 'col-span-full': stacked } : 'flex-1'"
		>
			<Checkbox
				v-if="showCheckbox"
				:model-value="selected ?? false"
				:aria-label="formatMessage(messages.selectProject, { project: projectTitle })"
				:disabled="isDisabled"
				class="shrink-0"
				@update:model-value="(value, event) => emit('select', value, event)"
			/>

			<div
				class="flex min-w-0 items-center gap-3 transition-[filter,opacity] duration-200"
				:class="contentDimClass"
			>
				<div v-tooltip="installTooltip" class="relative flex shrink-0 items-center">
					<ContentCardItemIcon
						:src="project.icon_url"
						:alt="projectTitle"
						:tint-by="project.id"
						:embedded-icon="embeddedIcon"
					/>
					<div
						v-if="installing"
						class="absolute inset-0 flex items-center justify-center rounded-lg bg-black/20"
					>
						<ProgressSpinner
							v-if="installProgress != null && installProgress > 0"
							:progress="installProgress"
							:max="100"
							class="size-5 text-white"
						/>
						<SpinnerIcon v-else class="size-5 animate-spin text-white" />
					</div>
				</div>
				<div class="flex min-w-0 flex-col gap-0.5">
					<div class="flex min-w-0 items-center gap-1">
						<AutoLink
							:target="
								typeof projectLink === 'string' && projectLink.startsWith('http')
									? '_blank'
									: undefined
							"
							:to="projectLink"
							class="inline-flex min-w-0 items-center gap-1 font-semibold leading-6 text-contrast !decoration-contrast"
							:class="{ 'hover:underline': projectLink }"
						>
							<component
								:is="projectTypeIcon"
								v-if="projectTypeIcon"
								v-tooltip="projectTypeLabel"
								class="mx-0.5 size-5 shrink-0 text-icon"
								aria-hidden="true"
							/>
							<span v-if="projectTypeIcon" class="sr-only">{{ projectTypeLabel }}: </span>
							<span class="min-w-0 truncate">{{ projectTitle }}</span>
						</AutoLink>
						<slot name="title-badges" />
						<span
							v-if="synced && hideActions"
							v-tooltip="syncStatusLabel"
							role="img"
							class="inline-flex shrink-0 cursor-help items-center justify-center rounded-md bg-highlight-blue px-2.5 py-1 text-brand-blue"
							tabindex="0"
						>
							<Link2Icon class="size-5" aria-hidden="true" />
						</span>
						<span
							v-if="isClientOnly"
							v-tooltip="formatMessage(clientWarningMessage)"
							class="inline-flex size-5 shrink-0 cursor-help items-center justify-center"
							tabindex="0"
						>
							<TriangleAlertIcon class="pointer-events-none size-4 text-orange" />
						</span>
					</div>

					<div class="flex min-w-0 items-center gap-1">
						<template v-if="source">
							<AutoLink
								:target="
									typeof source.link === 'string' && source.link.startsWith('http')
										? '_blank'
										: undefined
								"
								:to="source.link"
								class="flex min-w-0 items-center gap-1 !decoration-secondary"
								:class="{ 'hover:underline': source.link }"
							>
								<Avatar
									:src="source.project.icon_url"
									:alt="source.project.title"
									:tint-by="source.project.id"
									size="1.25rem"
									no-shadow
									class="mx-0.5 shrink-0 !rounded"
								/>
								<span class="truncate text-sm leading-5 text-secondary">
									{{ source.project.title }}
								</span>
							</AutoLink>
						</template>
						<AutoLink
							v-else-if="owner"
							:target="
								typeof owner.link === 'string' && owner.link.startsWith('http')
									? '_blank'
									: undefined
							"
							:to="owner.link"
							class="flex min-w-0 items-center gap-1 !decoration-secondary"
							:class="{ 'hover:underline': owner.link }"
						>
							<Avatar
								:src="owner.avatar_url"
								:alt="owner.name"
								size="1.5rem"
								:circle="owner.type === 'user'"
								no-shadow
								class="shrink-0"
							/>
							<span class="truncate text-sm leading-5 text-secondary">{{ owner.name }}</span>
						</AutoLink>
						<span v-else-if="external" class="flex items-center gap-1 text-secondary">
							<UploadIcon class="mx-1 size-4 shrink-0" />
							<span class="text-sm leading-5">{{
								formatMessage(
									overrideFile
										? messages.overrideFile
										: externalFile
											? messages.externalFile
											: messages.uploaded,
								)
							}}</span>
						</span>
						<template
							v-if="
								showVersion &&
								version?.version_number &&
								!external &&
								(!tableLayout || !separateVersion)
							"
						>
							<BulletDivider
								class="shrink-0"
								:class="tableLayout ? undefined : '@[800px]:hidden'"
							/>
							<AutoLink
								:target="
									typeof versionLink === 'string' && versionLink.startsWith('http')
										? '_blank'
										: undefined
								"
								:to="versionLink"
								class="min-w-0 text-sm leading-5 text-secondary !decoration-secondary"
								:class="[
									tableLayout ? undefined : '@[800px]:hidden',
									{ 'hover:underline': versionLink },
								]"
							>
								<span
									ref="compactVersionNumberRef"
									v-tooltip="
										() => truncatedTooltip(compactVersionNumberRef, version?.version_number ?? '')
									"
									class="block truncate"
								>
									{{ version.version_number }}
								</span>
							</AutoLink>
						</template>
					</div>
				</div>
			</div>
		</div>

		<div v-if="enabledForColumn || enabledFor" class="min-w-0">
			<ContentEnabledFor
				v-if="enabledFor"
				:reserve-status-space="enabledForColumn"
				:model-value="enabledFor"
				:loading="installing"
				:disabled="isDisabled"
				:disabled-tooltip="isDisabled ? disabledTooltip : undefined"
				@update:model-value="(side, value) => emit('update:enabled-for', side, value)"
			/>
		</div>

		<div
			v-if="showVersion && (!tableLayout || separateVersion)"
			class="min-w-0 flex-col gap-0.5 transition-[filter,opacity] duration-200"
			:class="[tableLayout ? 'flex' : 'hidden flex-1 @[800px]:flex', contentDimClass]"
		>
			<template v-if="version">
				<AutoLink
					v-if="version.version_number"
					v-tooltip="() => truncatedTooltip(versionNumberRef, version?.version_number ?? '')"
					:target="
						typeof versionLink === 'string' && versionLink.startsWith('http') ? '_blank' : undefined
					"
					:to="versionLink"
					class="inline-flex min-w-0 font-semibold leading-6 text-contrast !decoration-contrast"
					:class="{ 'hover:underline': versionLink, 'cursor-pointer': versionLink }"
				>
					<span ref="versionNumberRef" class="min-w-0 truncate">{{
						version.version_number.slice(0, Math.ceil(version.version_number.length / 2))
					}}</span
					><span class="min-w-0 max-w-[50%] truncate">{{
						version.version_number.slice(Math.ceil(version.version_number.length / 2))
					}}</span>
				</AutoLink>
				<span
					v-tooltip="() => truncatedTooltip(fileNameRef, version?.file_name ?? '')"
					class="flex min-w-0 leading-6 text-secondary"
				>
					<span ref="fileNameRef" class="min-w-0 truncate">{{
						version.file_name.slice(0, Math.ceil(version.file_name.length / 2))
					}}</span
					><span class="min-w-0 max-w-[50%] truncate">{{
						version.file_name.slice(Math.ceil(version.file_name.length / 2))
					}}</span>
				</span>
			</template>
		</div>

		<div
			v-if="!hideActions"
			class="flex shrink-0 items-center justify-end gap-2 transition-colors duration-200"
			:class="
				tableLayout
					? tableLayout === 'narrow'
						? 'justify-self-start'
						: 'justify-self-end'
					: 'min-w-[160px]'
			"
		>
			<slot name="additionalButtonsLeft" />
			<span
				v-if="synced"
				v-tooltip="syncStatusLabel"
				role="img"
				tabindex="0"
				class="inline-flex shrink-0 cursor-help items-center justify-center rounded-md bg-highlight-blue px-2.5 py-1 text-brand-blue focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-shadow"
			>
				<Link2Icon class="size-5" aria-hidden="true" />
			</span>

			<!-- Fixed width container to reserve space for update/switch version button -->
			<div
				v-if="
					(locked && !required) ||
					(hasUpdateListener && hasUpdate) ||
					(hasSwitchVersionListener && version && !hideSwitchVersion)
				"
				class="flex w-9 shrink-0 items-center justify-center"
			>
				<IconButton
					v-if="locked && !required"
					v-tooltip="formatMessage(messages.frozen)"
					type="quiet"
					:label="formatMessage(messages.frozen)"
					disabled
				>
					<LockIcon class="size-5" />
				</IconButton>
				<IconButton
					v-else-if="hasUpdate"
					v-tooltip="updateLabel"
					type="quiet"
					color="green"
					:label="updateLabel"
					:disabled="isDisabled"
					class="hover:!bg-green focus-visible:!bg-green hover:!text-[var(--color-accent-contrast)] focus-visible:!text-[var(--color-accent-contrast)]"
					@click="emit('update')"
				>
					<DownloadIcon class="size-5" />
				</IconButton>
				<IconButton
					v-else-if="hasSwitchVersionListener && version && !hideSwitchVersion"
					v-tooltip="switchVersionLabel"
					type="quiet"
					:label="switchVersionLabel"
					:disabled="isDisabled"
					@click="emit('switchVersion')"
				>
					<ArrowLeftRightIcon class="size-5" />
				</IconButton>
			</div>

			<Toggle
				v-if="enabled !== undefined && !hideToggle && !required"
				v-tooltip="toggleTooltip"
				:model-value="!isContentDisabled"
				:disabled="isToggleDisabled"
				:aria-label="projectTitle"
				class="my-auto"
				@update:model-value="(val) => emit('update:enabled', val as boolean)"
			/>

			<IconButton
				v-if="required"
				v-tooltip="formatMessage(messages.required)"
				type="quiet"
				:label="formatMessage(messages.required)"
				disabled
			>
				<LockIcon class="size-5" />
			</IconButton>
			<IconButton
				v-else-if="hasDeleteListener && !props.hideDelete"
				v-tooltip="deleteLabel"
				type="quiet"
				:label="deleteLabel"
				:disabled="isDisabled"
				@click="emit('delete', $event)"
				@mouseenter="deleteHovered = true"
				@mouseleave="deleteHovered = false"
			>
				<span class="relative size-5">
					<TrashIcon
						class="absolute inset-0 size-5 text-secondary transition-opacity duration-200"
						:class="deleteHovered && shiftHeld ? 'opacity-0' : 'opacity-100'"
					/>
					<TrashExclamationIcon
						class="absolute inset-0 size-5 text-red transition-opacity duration-200"
						:class="deleteHovered && shiftHeld ? 'opacity-100' : 'opacity-0'"
					/>
				</span>
			</IconButton>

			<slot name="additionalButtonsRight" />

			<template v-if="overflowOptions?.length">
				<TeleportOverflowMenu
					v-if="overflowMenuActive"
					ref="overflowMenu"
					type="quiet"
					label="More options"
					:options="overflowOptions"
					:disabled="isDisabled"
				>
					<MoreVerticalIcon class="size-5" />
				</TeleportOverflowMenu>
				<IconButton
					v-else
					type="quiet"
					label="More options"
					:disabled="isDisabled"
					aria-haspopup="menu"
					:aria-expanded="false"
					@click="openOverflowMenu"
					@pointerenter="overflowMenuActive = true"
				>
					<MoreVerticalIcon class="size-5" />
				</IconButton>
			</template>
		</div>
	</div>
</template>
