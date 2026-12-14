import { useSessionStorage } from '@vueuse/core'
import type { Ref } from 'vue'
import { computed, ref } from 'vue'

import type { ContentItem } from '../types'

export type ContentSortMode =
	| 'alphabetical-asc'
	| 'alphabetical-desc'
	| 'date-added-newest'
	| 'date-added-oldest'

export const contentSortModes: readonly ContentSortMode[] = [
	'alphabetical-asc',
	'alphabetical-desc',
	'date-added-newest',
	'date-added-oldest',
]

const defaultSortMode: ContentSortMode = 'alphabetical-asc'

export function getContentItemDisplayName(item: ContentItem) {
	return item.project?.title ?? item.embedded_metadata?.name ?? item.file_name
}

const collator = new Intl.Collator()

interface SortEntry {
	item: ContentItem
	name: string
	added: string
}

function compareByName(a: SortEntry, b: SortEntry) {
	return collator.compare(a.name, b.name) || collator.compare(a.item.file_name, b.item.file_name)
}

/**
 * Sorting compares every pair of items many times, so the lowercase name is computed once per item
 * instead of once per comparison, and one shared collator does the comparing.
 */
export function sortContentItems(items: ContentItem[], mode: ContentSortMode) {
	const entries: SortEntry[] = items.map((item) => ({
		item,
		name: getContentItemDisplayName(item).toLowerCase(),
		added: item.date_added ?? '',
	}))
	switch (mode) {
		case 'alphabetical-desc':
			entries.sort((a, b) => compareByName(b, a))
			break
		case 'date-added-newest':
			entries.sort((a, b) => collator.compare(b.added, a.added) || compareByName(a, b))
			break
		case 'date-added-oldest':
			entries.sort((a, b) => collator.compare(a.added, b.added) || compareByName(a, b))
			break
		default:
			entries.sort(compareByName)
	}
	return entries.map((entry) => entry.item)
}

/**
 * Sorts content items by the selected mode, defaulting to A-Z. When `persistKey` is provided the
 * mode is kept in session storage.
 */
export function useContentSort(items: Ref<ContentItem[]>, persistKey?: string) {
	const sortMode = persistKey
		? useSessionStorage<ContentSortMode>(`content-sort:${persistKey}`, defaultSortMode)
		: ref<ContentSortMode>(defaultSortMode)
	if (!contentSortModes.includes(sortMode.value)) sortMode.value = defaultSortMode

	const hasDateAdded = computed(() => items.value.some((item) => !!item.date_added))
	const sortedItems = computed(() => sortContentItems(items.value, sortMode.value))

	function resetSortMode() {
		sortMode.value = defaultSortMode
	}

	return { sortMode, sortedItems, hasDateAdded, resetSortMode }
}
