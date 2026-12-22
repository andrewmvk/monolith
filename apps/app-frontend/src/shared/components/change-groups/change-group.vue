<template>
	<section :aria-label="label" class="overflow-hidden rounded-xl">
		<header class="flex min-h-11 flex-wrap items-center gap-x-3 gap-y-1 bg-surface-3 px-4 py-2">
			<component
				:is="groupIcons[group.id]"
				class="size-4 shrink-0 text-secondary"
				aria-hidden="true"
			/>
			<h3 class="m-0 text-sm font-semibold text-contrast">{{ label }}</h3>
			<span v-if="group.id !== 'game'" class="text-sm tabular-nums text-secondary">
				{{ group.rows.length }}
			</span>
			<div v-if="group.choices > 0" class="ml-auto flex flex-wrap items-center gap-x-3 gap-y-1">
				<span
					v-tooltip="formatMessage(messages.needsChoice)"
					role="img"
					tabindex="0"
					:aria-label="formatMessage(messages.choiceCount, { count: group.choices })"
					class="flex items-center gap-1 text-orange"
				>
					<PencilIcon class="size-4" aria-hidden="true" />
					<span class="text-sm font-medium tabular-nums">{{ group.choices }}</span>
				</span>
				<SegmentedControl
					v-if="group.choices >= 2"
					:model-value="groupChoice"
					:items="choiceItems"
					:neutral-items="neutralChoices"
					:format-label="choiceLabel"
					:aria-label="formatMessage(hasOwnerChoices ? messages.editedFiles : messages.resolveAll)"
					@update:model-value="setGroup"
				/>
			</div>
		</header>
		<ul role="list" class="m-0 flex list-none flex-col divide-y divide-surface-3 bg-surface-1 p-0">
			<li
				v-for="row in visibleRows"
				:key="row.id"
				:aria-label="
					formatMessage(messages.rowLabel, { change: changeLabel(row), name: rowName(row) })
				"
				class="isolate flex min-h-12 flex-wrap items-center gap-x-3 gap-y-2 px-4 py-2"
				:style="row.external ? externalStyle : undefined"
			>
				<component
					:is="changeSymbols[row.change].icon"
					v-tooltip="changeLabel(row)"
					class="size-5 shrink-0 p-0.5"
					:class="changeSymbols[row.change].tone"
					aria-hidden="true"
				/>
				<div v-tooltip="row.fullPath ?? undefined" class="flex min-w-0 flex-1 flex-col gap-0.5">
					<span class="flex min-w-0 items-center gap-1.5">
						<span
							class="line-clamp-2 text-sm font-medium [overflow-wrap:anywhere]"
							:class="row.change === 'removed' ? 'text-secondary line-through' : 'text-contrast'"
						>
							{{ rowName(row) }}
						</span>
						<CircleAlertIcon
							v-if="row.external"
							v-tooltip="formatMessage(messages.unpublished)"
							class="size-4 shrink-0 text-orange"
							aria-hidden="true"
						/>
					</span>
					<span
						v-if="marker(row) || row.folder"
						class="flex min-w-0 items-center gap-1 text-xs text-secondary"
					>
						<span
							v-if="marker(row)"
							v-tooltip="marker(row)?.detail"
							class="shrink-0"
							:class="marker(row)?.tone"
						>
							{{ marker(row)?.text }}
						</span>
						<span v-if="marker(row) && row.folder" class="shrink-0" aria-hidden="true">·</span>
						<template v-if="row.folder">
							<span class="truncate @[600px]:hidden">{{ row.shortFolder }}</span>
							<span class="hidden truncate @[600px]:inline">{{ row.folder }}</span>
						</template>
					</span>
					<span
						v-if="row.detail"
						class="line-clamp-2 text-xs text-secondary [overflow-wrap:anywhere]"
					>
						{{ row.detail }}
					</span>
				</div>
				<span
					v-if="row.version"
					v-tooltip="row.version"
					class="min-w-0 max-w-[45%] shrink truncate text-right font-mono text-xs tabular-nums text-primary"
				>
					{{ row.version }}
				</span>
				<div
					v-if="$slots['row-action'] || row.children"
					class="ml-auto flex shrink-0 items-center gap-3"
				>
					<slot name="row-action" :row="row" />
					<Button
						v-if="row.children"
						type="quiet"
						size="sm"
						:aria-expanded="expanded.has(row.id)"
						@click="toggleChanges(row.id)"
					>
						<span class="tabular-nums">
							{{ formatMessage(messages.changeCount, { count: row.children.length }) }}
						</span>
						<ChevronDownIcon
							class="transition-transform duration-200 motion-reduce:transition-none"
							:class="{ 'rotate-180': expanded.has(row.id) }"
							aria-hidden="true"
						/>
					</Button>
				</div>
				<div
					v-if="(row.conflict || row.choosable) && row.configPath"
					class="basis-full pl-8 @[560px]:basis-auto @[560px]:pl-0"
				>
					<SegmentedControl
						:model-value="choices[row.configPath] ?? 'mine'"
						:items="choiceItems"
						:neutral-items="neutralChoices"
						:format-label="choiceLabel"
						:aria-label="
							formatMessage(messages.choiceFor, { path: row.choiceName ?? row.configPath })
						"
						@update:model-value="setChoice(row.configPath, $event)"
					/>
				</div>
				<div v-if="row.children && expanded.has(row.id)" class="w-full pl-[9.5px]">
					<ul
						role="list"
						class="m-0 flex list-none flex-col gap-1 border-0 border-l border-solid border-surface-5 p-0 pl-[21.5px]"
					>
						<li
							v-for="child in row.children"
							:key="child.id"
							class="flex min-h-9 items-center gap-3"
						>
							<div class="flex min-w-0 flex-1 flex-col gap-0.5">
								<span class="text-sm text-contrast [overflow-wrap:anywhere]">
									{{ child.name || changeLabel(child) }}
								</span>
								<span
									v-if="child.detail"
									class="line-clamp-2 text-xs text-secondary [overflow-wrap:anywhere]"
								>
									{{ child.detail }}
								</span>
							</div>
							<div v-if="$slots['row-action']" class="shrink-0">
								<slot name="row-action" :row="child" nested />
							</div>
						</li>
					</ul>
				</div>
			</li>
		</ul>
		<div v-if="hiddenCount > 0" class="flex justify-center bg-surface-1 px-4 py-2">
			<Button type="outlined" @click="showMore">
				{{ formatMessage(messages.showMore, { count: nextPageCount }) }}
			</Button>
		</div>
	</section>
</template>

<script setup lang="ts">
import {
	BanIcon,
	ChevronDownIcon,
	CircleAlertIcon,
	FileCogIcon,
	GameIcon,
	PackageIcon,
	PencilIcon,
} from '@modrinth/assets'
import {
	Button,
	defineMessages,
	type MessageDescriptor,
	SegmentedControl,
	useVIntl,
} from '@modrinth/ui'
import { type Component, computed, ref, watch } from 'vue'

import type { ConfigConflictReason } from '@/platform/app-lib/server-invites/types'

import type { ChangeChoice, ChangeGroup, ChangeRow, GroupId } from './change-groups'
import { changeSymbols } from './change-symbols'

const props = defineProps<{ group: ChangeGroup; theirsLabel?: string; pageSize?: number }>()

const choices = defineModel<Record<string, ChangeChoice>>({ required: true })

const { formatMessage } = useVIntl()

const messages = defineMessages({
	needsChoice: { id: 'server-invites.config.needs-choice', defaultMessage: 'Needs your choice' },
	choiceCount: {
		id: 'server-invites.changes.choice-count',
		defaultMessage:
			'{count, plural, one {# file needs your choice} other {# files need your choice}}',
	},
	editedFiles: { id: 'server-invites.config.edited-files', defaultMessage: 'Edited files:' },
	resolveAll: { id: 'modpack-history.changes.resolve-all', defaultMessage: 'Changed by both:' },
	keepMine: { id: 'server-invites.config.keep-mine', defaultMessage: 'Keep mine' },
	useOwners: { id: 'server-invites.config.use-owners', defaultMessage: "Use owner's" },
	choiceFor: { id: 'server-invites.config.choice-for', defaultMessage: 'Choice for {path}' },
	rowLabel: { id: 'server-invites.changes.row-label', defaultMessage: '{change}: {name}' },
	unpublished: {
		id: 'server-invites.changes.unpublished',
		defaultMessage: 'Not published on Modrinth',
	},
	dependency: { id: 'server-invites.changes.dependency', defaultMessage: 'Dependency' },
	disabled: { id: 'server-invites.changes.disabled', defaultMessage: 'Disabled' },
	keptDetail: {
		id: 'server-invites.changes.kept-detail',
		defaultMessage: 'You edited it, so it stays',
	},
	conflictEdited: {
		id: 'server-invites.changes.conflict-edited',
		defaultMessage: 'Edited by you',
	},
	conflictEditedDetail: {
		id: 'server-invites.changes.conflict-edited-detail',
		defaultMessage:
			'You changed this file after the owner’s version was installed, and the update changes it too.',
	},
	conflictKept: {
		id: 'server-invites.changes.conflict-kept',
		defaultMessage: 'Kept yours before',
	},
	conflictKeptDetail: {
		id: 'server-invites.changes.conflict-kept-detail',
		defaultMessage:
			'You kept your own version of this file last time, and the owner has changed it again.',
	},
	conflictExisting: {
		id: 'server-invites.changes.conflict-existing',
		defaultMessage: 'Already on your computer',
	},
	conflictExistingDetail: {
		id: 'server-invites.changes.conflict-existing-detail',
		defaultMessage:
			'This file was on your computer before the owner shared it, and it differs from the owner’s version.',
	},
	conflictWaiting: {
		id: 'server-invites.changes.conflict-waiting',
		defaultMessage: 'Waiting for your choice',
	},
	conflictWaitingDetail: {
		id: 'server-invites.changes.conflict-waiting-detail',
		defaultMessage:
			'This file differs from the owner’s version, and you have not chosen which one to keep yet.',
	},
	gameVersion: { id: 'server-invites.changes.game-version', defaultMessage: 'Game version' },
	loader: { id: 'server-invites.changes.loader', defaultMessage: 'Loader' },
	changeCount: {
		id: 'modpack-history.changes.change-count',
		defaultMessage: '{count, plural, one {# change} other {# changes}}',
	},
	showMore: {
		id: 'modpack-history.changes.show-more',
		defaultMessage: 'Show {count, number} more',
	},
})

const groupMessages = defineMessages({
	game: { id: 'server-invites.changes.group.game', defaultMessage: 'Game and loader' },
	mods: { id: 'server-invites.changes.group.mods', defaultMessage: 'Mods' },
	configs: { id: 'server-invites.changes.group.configs', defaultMessage: 'Configs' },
	inapplicable: {
		id: 'modpack-history.changes.group.inapplicable',
		defaultMessage: 'Your changes that do not apply',
	},
})

const groupIcons: Record<GroupId, Component> = {
	game: GameIcon,
	mods: PackageIcon,
	configs: FileCogIcon,
	inapplicable: BanIcon,
}

const externalStyle = {
	backgroundColor: 'color-mix(in srgb, var(--color-orange) 10%, transparent)',
}

const choiceItems: ChangeChoice[] = ['mine', 'theirs']
const neutralChoices: ChangeChoice[] = ['mine']

const label = computed(() => formatMessage(groupMessages[props.group.id]))

const shownCount = ref(props.pageSize ?? Infinity)
const visibleRows = computed(() => props.group.rows.slice(0, shownCount.value))
const hiddenCount = computed(() => props.group.rows.length - visibleRows.value.length)
const nextPageCount = computed(() => Math.min(hiddenCount.value, props.pageSize ?? 0))

watch(
	() => props.pageSize,
	(size) => {
		shownCount.value = size ?? Infinity
	},
)

function showMore() {
	shownCount.value += props.pageSize ?? 0
}

const expanded = ref(new Set<string>())

function toggleChanges(rowId: string) {
	if (!expanded.value.delete(rowId)) expanded.value.add(rowId)
}

const conflictPaths = computed(() =>
	props.group.rows.flatMap((row) => (row.conflict && row.configPath ? [row.configPath] : [])),
)

const hasOwnerChoices = computed(() => props.group.rows.some((row) => row.conflict && row.reason))

const groupChoice = computed<ChangeChoice | undefined>(() => {
	const picked = conflictPaths.value.map((path) => choices.value[path] ?? 'mine')
	if (picked.every((choice) => choice === 'mine')) return 'mine'
	if (picked.every((choice) => choice === 'theirs')) return 'theirs'
	return undefined
})

function changeLabel(row: ChangeRow) {
	return formatMessage(changeSymbols[row.change].label)
}

function rowName(row: ChangeRow) {
	if (row.item === 'game') return formatMessage(messages.gameVersion)
	if (row.item === 'loader') return formatMessage(messages.loader)
	return row.name
}

const conflictMarkers: Record<
	ConfigConflictReason,
	{ text: MessageDescriptor; detail: MessageDescriptor }
> = {
	edited: { text: messages.conflictEdited, detail: messages.conflictEditedDetail },
	kept: { text: messages.conflictKept, detail: messages.conflictKeptDetail },
	existing: { text: messages.conflictExisting, detail: messages.conflictExistingDetail },
	waiting: { text: messages.conflictWaiting, detail: messages.conflictWaitingDetail },
}

function marker(row: ChangeRow) {
	if (row.conflict && !row.reason) {
		return row.field ? { text: row.field, detail: undefined, tone: 'text-orange' } : null
	}
	if (row.conflict) {
		const found = conflictMarkers[row.reason ?? 'edited']
		return {
			text: formatMessage(found.text),
			detail: formatMessage(found.detail),
			tone: 'text-orange',
		}
	}
	if (row.change === 'kept') {
		return { text: formatMessage(messages.keptDetail), detail: undefined, tone: '' }
	}
	if (row.disabled) {
		return { text: formatMessage(messages.disabled), detail: undefined, tone: '' }
	}
	if (row.dependency) {
		return { text: formatMessage(messages.dependency), detail: undefined, tone: '' }
	}
	return null
}

function choiceLabel(choice: ChangeChoice) {
	if (choice === 'mine') return formatMessage(messages.keepMine)
	return props.theirsLabel ?? formatMessage(messages.useOwners)
}

function setChoice(path: string, choice: ChangeChoice | undefined) {
	if (choice) choices.value = { ...choices.value, [path]: choice }
}

function setGroup(choice: ChangeChoice | undefined) {
	if (!choice) return
	choices.value = {
		...choices.value,
		...Object.fromEntries(conflictPaths.value.map((path) => [path, choice])),
	}
}
</script>
