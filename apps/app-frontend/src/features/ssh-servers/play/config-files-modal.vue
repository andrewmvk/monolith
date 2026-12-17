<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header)"
		width="46rem"
		max-width="calc(100vw - 2rem)"
		scrollable
		actions-divider
		:on-hide="handleHide"
	>
		<div class="flex flex-col gap-4">
			<p class="m-0 text-primary">
				<span class="font-semibold text-contrast">{{ formatMessage(messages.introTitle) }}</span>
			</p>

			<p v-if="query.isPending.value" class="m-0 flex items-center gap-2 text-primary">
				<SpinnerIcon class="animate-spin" aria-hidden="true" />
				{{ formatMessage(messages.loading) }}
			</p>
			<p v-else-if="files.length === 0" class="m-0 text-secondary">
				{{ formatMessage(messages.empty) }}
			</p>
			<template v-else>
				<div class="flex flex-col gap-3">
					<div class="flex items-center justify-between gap-2">
						<FileBreadcrumbs
							:breadcrumbs="breadcrumbs"
							:is-editing="false"
							@navigate="navigateToSegment"
							@navigate-home="() => navigateToSegment(-1)"
						/>
						<div class="flex w-1/2 min-w-0 shrink-0 items-center">
							<Input
								:model-value="search"
								:icon="SearchIcon"
								type="search"
								name="search"
								autocomplete="off"
								:placeholder="formatMessage(messages.searchPlaceholder)"
								size="medium"
								wrapper-class="min-w-0 flex-1"
								@update:model-value="search = $event"
							/>
						</div>
					</div>
					<FilterPills v-model="filters" :options="filterOptions">
						<template #all>{{ formatMessage(messages.filterAll) }}</template>
					</FilterPills>
				</div>

				<div
					class="@container overflow-hidden rounded-[20px] border border-solid border-surface-4 shadow-sm"
				>
					<div class="h-[clamp(200px,calc(100vh-540px),380px)] overflow-y-auto">
						<FileTableHeader
							:sort-field="sortField"
							:sort-desc="sortDesc"
							:all-selected="allSelected"
							:some-selected="someSelected"
							:is-stuck="false"
							hide-dates
							hide-actions
							@sort="handleSort"
							@toggle-all="toggleAll"
						/>
						<FileTableRow
							v-for="(item, index) in rows"
							:key="item.path"
							:name="item.name"
							:path="item.path"
							:type="item.type"
							:size="item.size"
							:count="item.count"
							:created="item.created"
							:modified="item.modified"
							:index="index"
							:is-last="false"
							:selected="isRowSelected(item)"
							:indeterminate="isRowIndeterminate(item)"
							:select-disabled="isRowDisabled(item)"
							:select-disabled-tooltip="rowDisabledReason(item)"
							hide-actions
							hide-dates
							disable-drag
							@navigate="navigateToFolder(item)"
							@toggle-select="toggleRow(item)"
						>
							<template #meta>
								<template v-if="item.type === 'directory'">
									<TagItem v-if="stats.get(item.path)?.isNew">
										{{ formatMessage(messages.folderNew, { count: stats.get(item.path)?.isNew }) }}
									</TagItem>
								</template>
								<template v-else-if="byPath.get(item.path)">
									<TagItem v-if="byPath.get(item.path)?.eligibility === 'too_large'">
										{{ formatMessage(messages.tooLarge) }}
									</TagItem>
									<TagItem v-else-if="byPath.get(item.path)?.eligibility === 'not_text'">
										{{ formatMessage(messages.notText) }}
									</TagItem>
									<TagItem v-else-if="byPath.get(item.path)?.eligibility === 'unreadable'">
										{{ formatMessage(messages.unreadable) }}
									</TagItem>
									<TagItem
										v-else-if="byPath.get(item.path)?.is_new"
										v-tooltip="formatMessage(messages.newFileTooltip)"
									>
										{{ formatMessage(messages.newFile) }}
									</TagItem>
								</template>
							</template>
						</FileTableRow>
						<p
							v-if="rows.length === 0"
							class="m-0 border-0 border-t border-solid border-surface-4 bg-surface-2 p-3 text-primary"
						>
							{{ formatMessage(messages.noMatch) }}
						</p>
						<div
							v-if="hiddenMatches > 0"
							class="flex flex-col items-center gap-2 border-0 border-t border-solid border-surface-4 bg-surface-2 p-3"
						>
							<span class="text-sm text-secondary">
								{{
									formatMessage(messages.shownCount, {
										shown: rows.length,
										total: listed.length,
									})
								}}
							</span>
							<Button type="outlined" @click="limit += PAGE_SIZE">
								{{ formatMessage(messages.showMore) }}
							</Button>
						</div>
					</div>
				</div>
				<p v-if="query.data.value?.truncated" class="m-0 text-sm text-secondary">
					{{ formatMessage(messages.truncated) }}
				</p>
			</template>
		</div>

		<template #actions>
			<div class="flex flex-wrap items-center justify-between gap-3">
				<span class="text-primary">
					{{
						formatMessage(messages.summary, {
							count: picked.length,
							size: formatBytes(pickedSize),
						})
					}}
				</span>
				<div class="flex gap-2">
					<Button type="outlined" @click="modal?.hide()">
						<XIcon aria-hidden="true" />
						{{ formatMessage(commonMessages.cancelButton) }}
					</Button>
					<Button
						type="colored"
						color="brand"
						:loading="saving"
						:disabled="query.isPending.value"
						@click="save"
					>
						<CheckIcon aria-hidden="true" />
						{{ formatMessage(commonMessages.saveButton) }}
					</Button>
				</div>
			</div>
		</template>
	</NewModal>
</template>

<script setup lang="ts">
import { CheckIcon, SearchIcon, SpinnerIcon, XIcon } from '@modrinth/assets'
import {
	breadcrumbPath,
	Button,
	childFolderPath,
	commonMessages,
	defineMessages,
	FileBreadcrumbs,
	type FileItem,
	FileTableHeader,
	FileTableRow,
	FilterPills,
	injectNotificationManager,
	Input,
	NewModal,
	pathSegments,
	TagItem,
	useFileSorting,
	useFormatBytes,
	useVIntl,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { refDebounced } from '@vueuse/core'
import { computed, ref, watch } from 'vue'

import {
	serverConfigCandidatesQueryOptions,
	serverInviteKeys,
} from '@/features/server-invites/queries'
import { saveServerConfigSelection } from '@/platform/app-lib/server-invites/commands'
import type { ConfigCandidate } from '@/platform/app-lib/server-invites/types'

import { useSshFailureNotifier } from '../error-messages'
import {
	eligiblePathsOf,
	flatItems,
	folderItems,
	folderStats,
	isEligible,
	matchesFilters,
	withSelection,
} from './config-review'

const props = defineProps<{ serverId: string }>()

const PAGE_SIZE = 200

const { formatMessage } = useVIntl()
const formatBytes = useFormatBytes()
const { addNotification } = injectNotificationManager()
const queryClient = useQueryClient()
const fail = useSshFailureNotifier()

const messages = defineMessages({
	header: { id: 'app.ssh-servers.play.config.header', defaultMessage: 'Config files' },
	introTitle: {
		id: 'app.ssh-servers.play.config.intro-title',
		defaultMessage: 'Pick the config files to send with each update.',
	},
	loading: {
		id: 'app.ssh-servers.play.config.loading',
		defaultMessage: 'Reading config files…',
	},
	empty: {
		id: 'app.ssh-servers.play.config.empty',
		defaultMessage: 'This server has no config files.',
	},
	noMatch: { id: 'app.ssh-servers.play.config.no-match', defaultMessage: 'No files match.' },
	searchPlaceholder: {
		id: 'app.ssh-servers.play.config.search',
		defaultMessage: 'Search config files',
	},
	filterAll: { id: 'app.ssh-servers.play.config.filter-all', defaultMessage: 'All' },
	filterNew: { id: 'app.ssh-servers.play.config.filter-new', defaultMessage: 'New' },
	filterSelected: {
		id: 'app.ssh-servers.play.config.filter-selected',
		defaultMessage: 'Selected',
	},
	tooLarge: { id: 'app.ssh-servers.play.config.too-large', defaultMessage: 'Too large' },
	tooLargeTooltip: {
		id: 'app.ssh-servers.play.config.too-large-tooltip',
		defaultMessage: 'This file is too large to send.',
	},
	notText: { id: 'app.ssh-servers.play.config.not-text', defaultMessage: 'Not a text file' },
	notTextTooltip: {
		id: 'app.ssh-servers.play.config.not-text-tooltip',
		defaultMessage: 'The app sends text files only.',
	},
	unreadable: { id: 'app.ssh-servers.play.config.unreadable', defaultMessage: 'Cannot read' },
	unreadableTooltip: {
		id: 'app.ssh-servers.play.config.unreadable-tooltip',
		defaultMessage: 'The app cannot read this file on the server.',
	},
	newFile: { id: 'app.ssh-servers.play.config.new', defaultMessage: 'New' },
	newFileTooltip: {
		id: 'app.ssh-servers.play.config.new-tooltip',
		defaultMessage: 'This file is new since your last check.',
	},
	folderNew: { id: 'app.ssh-servers.play.config.folder-new', defaultMessage: '{count} new' },
	shownCount: {
		id: 'app.ssh-servers.play.config.shown-count',
		defaultMessage: 'Showing {shown} of {total} files',
	},
	showMore: { id: 'app.ssh-servers.play.config.show-more', defaultMessage: 'Show more' },
	truncated: {
		id: 'app.ssh-servers.play.config.truncated',
		defaultMessage: 'The list is not complete. The config folder has too many files.',
	},
	summary: {
		id: 'app.ssh-servers.play.config.summary',
		defaultMessage: '{count, plural, one {# file} other {# files}} selected ({size})',
	},
	saved: { id: 'app.ssh-servers.play.config.saved', defaultMessage: 'Config files saved' },
	savedText: {
		id: 'app.ssh-servers.play.config.saved-text',
		defaultMessage:
			'{count, plural, one {# file goes} other {# files go}} out with the next update.',
	},
	saveFailed: {
		id: 'app.ssh-servers.play.config.save-failed',
		defaultMessage: 'Failed to save the config files',
	},
	loadFailed: {
		id: 'app.ssh-servers.play.config.load-failed',
		defaultMessage: 'Failed to read the config files',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const saving = ref(false)
const open = ref(false)
const selected = ref<Set<string>>(new Set())
const currentPath = ref('/')
const search = ref('')
const filters = ref<string[]>([])
const limit = ref(PAGE_SIZE)
let afterSave: (() => void) | undefined
let savedFromAction = false

const searchQuery = refDebounced(search, 150)

const query = useQuery(
	computed(() => ({
		...serverConfigCandidatesQueryOptions(props.serverId),
		enabled: open.value,
	})),
)

const files = computed(() => query.data.value?.files ?? [])
const byPath = computed(() => new Map(files.value.map((file) => [file.path, file])))
const stats = computed(() => folderStats(files.value, selected.value))
const picked = computed(() =>
	files.value.filter((file) => isEligible(file) && selected.value.has(file.path)),
)
const pickedSize = computed(() => picked.value.reduce((total, file) => total + file.size, 0))
const breadcrumbs = computed(() => pathSegments(currentPath.value))

const flat = computed(() => searchQuery.value.trim() !== '' || filters.value.length > 0)

const listed = computed<FileItem[]>(() => {
	if (!flat.value) return folderItems(files.value, breadcrumbs.value.join('/'))
	const needle = searchQuery.value.trim().toLowerCase()
	return flatItems(
		files.value
			.filter((file) => !needle || file.path.toLowerCase().includes(needle))
			.filter((file) => matchesFilters(file, filters.value, selected.value.has(file.path))),
	)
})

const { sortField, sortDesc, sortedItems, handleSort, resetSort } = useFileSorting(listed)

const rows = computed(() =>
	flat.value ? sortedItems.value.slice(0, limit.value) : sortedItems.value,
)
const hiddenMatches = computed(() => listed.value.length - rows.value.length)

const rowPaths = computed(() => eligiblePathsOf(files.value, rows.value))
const allSelected = computed(
	() => rowPaths.value.length > 0 && rowPaths.value.every((path) => selected.value.has(path)),
)
const someSelected = computed(
	() => !allSelected.value && rowPaths.value.some((path) => selected.value.has(path)),
)

const filterOptions = computed(() => [
	{ id: 'new', label: formatMessage(messages.filterNew) },
	{ id: 'selected', label: formatMessage(messages.filterSelected) },
])

function candidateOf(item: FileItem): ConfigCandidate | undefined {
	return byPath.value.get(item.path)
}

function isRowSelected(item: FileItem) {
	if (item.type === 'directory') {
		const stat = stats.value.get(item.path)
		return !!stat && stat.total > 0 && stat.selected === stat.total
	}
	return selected.value.has(item.path)
}

function isRowIndeterminate(item: FileItem) {
	if (item.type !== 'directory') return false
	const stat = stats.value.get(item.path)
	return !!stat && stat.selected > 0 && stat.selected < stat.total
}

function isRowDisabled(item: FileItem) {
	if (item.type === 'directory') return (stats.value.get(item.path)?.total ?? 0) === 0
	const file = candidateOf(item)
	return !file || !isEligible(file)
}

function rowDisabledReason(item: FileItem) {
	const file = item.type === 'directory' ? undefined : candidateOf(item)
	switch (file?.eligibility) {
		case 'too_large':
			return formatMessage(messages.tooLargeTooltip)
		case 'not_text':
			return formatMessage(messages.notTextTooltip)
		case 'unreadable':
			return formatMessage(messages.unreadableTooltip)
		default:
			return undefined
	}
}

function toggleRow(item: FileItem) {
	if (isRowDisabled(item)) return
	const paths = eligiblePathsOf(files.value, [item])
	selected.value = withSelection(selected.value, paths, !isRowSelected(item))
}

function toggleAll() {
	selected.value = withSelection(selected.value, rowPaths.value, !allSelected.value)
}

watch(
	() => query.data.value,
	(review) => {
		if (!review) return
		selected.value = new Set(
			review.files.filter((file) => file.selected && isEligible(file)).map((file) => file.path),
		)
		currentPath.value = '/'
	},
)

watch(
	() => query.error.value,
	(error) => {
		if (!error) return
		fail(formatMessage(messages.loadFailed), error)
		modal.value?.hide()
	},
)

watch([searchQuery, filters], () => {
	limit.value = PAGE_SIZE
})

watch(currentPath, () => {
	clearSearch()
	resetSort()
})

function clearSearch() {
	search.value = ''
	filters.value = []
}

function navigateToSegment(index: number) {
	clearSearch()
	currentPath.value = breadcrumbPath(breadcrumbs.value, index)
}

function navigateToFolder(item: FileItem) {
	currentPath.value = childFolderPath(currentPath.value, item.name)
}

async function save() {
	saving.value = true
	try {
		await saveServerConfigSelection(
			props.serverId,
			picked.value.map((file) => file.path),
		)
	} catch (error) {
		fail(formatMessage(messages.saveFailed), error)
		return
	} finally {
		saving.value = false
	}
	void queryClient.invalidateQueries({ queryKey: serverInviteKeys.state(props.serverId) })
	addNotification({
		title: formatMessage(messages.saved),
		text: formatMessage(messages.savedText, { count: picked.value.length }),
		type: 'success',
	})
	const callback = afterSave
	afterSave = undefined
	savedFromAction = true
	modal.value?.hide()
	callback?.()
}

function handleHide() {
	open.value = false
	queryClient.removeQueries({ queryKey: serverInviteKeys.configCandidates(props.serverId) })
	clearSearch()
	currentPath.value = '/'
	if (!savedFromAction) afterSave = undefined
	savedFromAction = false
}

function show(options?: { onSaved?: () => void }) {
	afterSave = options?.onSaved
	savedFromAction = false
	open.value = true
	modal.value?.show()
}

defineExpose({ show })
</script>
