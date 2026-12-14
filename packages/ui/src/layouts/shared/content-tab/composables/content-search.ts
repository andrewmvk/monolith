import Fuse from 'fuse.js'
import type { Ref } from 'vue'
import { onScopeDispose, ref, watch, watchSyncEffect } from 'vue'
import { useRoute, useRouter } from 'vue-router'

const TYPING_DEBOUNCE_MS = 120

export function useContentSearch<T>(
	items: Ref<T[]>,
	keys: string[],
	options?: { threshold?: number; distance?: number; queryParam?: string },
) {
	const searchQuery = ref('')
	if (options?.queryParam) restoreSearchQueryFromRoute(searchQuery, options.queryParam)

	/**
	 * What the list is filtered by. It follows `searchQuery` a moment after the last keystroke, so
	 * typing does not search and re-render the table once per character. Clearing the search
	 * applies right away.
	 */
	const appliedQuery = ref(searchQuery.value)
	let typingTimer: ReturnType<typeof setTimeout> | undefined
	watch(searchQuery, (value) => {
		clearTimeout(typingTimer)
		if (!value) {
			appliedQuery.value = ''
			return
		}
		typingTimer = setTimeout(() => (appliedQuery.value = value), TYPING_DEBOUNCE_MS)
	})
	onScopeDispose(() => clearTimeout(typingTimer))

	if (options?.queryParam) syncAppliedQueryToRoute(appliedQuery, options.queryParam)

	const fuse = new Fuse<T>([], {
		keys,
		threshold: options?.threshold ?? 0.4,
		distance: options?.distance ?? 100,
	})
	let collectionStale = true
	watchSyncEffect(() => {
		void items.value
		collectionStale = true
	})

	function search(source: T[]): T[] {
		const query = appliedQuery.value.trim()
		if (!query) return source
		if (collectionStale) {
			fuse.setCollection(items.value)
			collectionStale = false
		}
		return fuse.search(query).map(({ item }) => item)
	}

	return { searchQuery, search }
}

function restoreSearchQueryFromRoute(searchQuery: Ref<string>, param: string) {
	const initial = useRoute().query[param]
	if (typeof initial === 'string') searchQuery.value = initial
}

/**
 * Keeps the search in the route query so back navigation restores it, while fresh visits to the
 * page start with an empty search.
 */
function syncAppliedQueryToRoute(appliedQuery: Ref<string>, param: string) {
	const route = useRoute()
	const router = useRouter()
	const path = route.path

	watch(appliedQuery, (value) => {
		if (route.path !== path) return
		router.replace({ query: { ...route.query, [param]: value || undefined } })
	})
}
