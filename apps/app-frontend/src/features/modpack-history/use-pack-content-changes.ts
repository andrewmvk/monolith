import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, onScopeDispose } from 'vue'

import type { ModpackOwner, RecordKind } from '@/platform/app-lib/modpack-history/types'

import {
	modpackHistoryKeys,
	reconciledModpackHistoryQueryOptions,
	storedModpackHistoryQueryOptions,
} from './queries'

const REFRESH_DELAY_MS = 1500
const SHOWN_KINDS: RecordKind[] = ['content_disabled', 'content_enabled', 'content_side_changed']
const PROJECT_TARGET = /^content:[a-z]+:project:(.+)$/
const DISABLED_SUFFIX = '.disabled'
const NO_CHANGES: RecordKind[] = []

function normalizedPath(path: string): string {
	return path.endsWith(DISABLED_SUFFIX) ? path.slice(0, -DISABLED_SUFFIX.length) : path
}

function addKind(map: Map<string, RecordKind[]>, key: string, kind: RecordKind) {
	const kinds = map.get(key)
	if (kinds) kinds.push(kind)
	else map.set(key, [kind])
}

export function usePackContentChanges(owner: () => ModpackOwner | null) {
	const queryClient = useQueryClient()
	const query = useQuery(
		computed(() => {
			const target = owner()
			return {
				...storedModpackHistoryQueryOptions(target ?? { kind: 'instance', id: '' }),
				enabled: target !== null,
			}
		}),
	)

	const current = computed(() => query.data.value?.current ?? null)
	const index = computed(() => {
		const byProject = new Map<string, RecordKind[]>()
		const byPath = new Map<string, RecordKind[]>()
		const history = current.value
		for (const record of history?.summary.active ? history.records : []) {
			if (!SHOWN_KINDS.includes(record.kind)) continue
			const project = PROJECT_TARGET.exec(record.target_key)?.[1]
			if (project) addKind(byProject, project, record.kind)
			addKind(byPath, normalizedPath(record.path), record.kind)
		}
		return { byProject, byPath }
	})

	let timer: ReturnType<typeof setTimeout> | undefined

	function refreshSoon() {
		clearTimeout(timer)
		timer = setTimeout(async () => {
			const target = owner()
			if (!target) return
			try {
				const data = await queryClient.fetchQuery({
					...reconciledModpackHistoryQueryOptions(target),
					staleTime: 0,
				})
				queryClient.setQueryData(modpackHistoryKeys.stored(target), data)
			} catch {
				return
			}
		}, REFRESH_DELAY_MS)
	}

	onScopeDispose(() => clearTimeout(timer))

	return {
		identity: computed(() => current.value?.summary.identity ?? null),
		packVersion: computed(() => current.value?.summary.version?.label ?? null),
		versionKey: computed(() => current.value?.summary.version?.version_key ?? null),
		changesOf: (
			projectId: string | null | undefined,
			path: string | null | undefined,
		): RecordKind[] =>
			(projectId ? index.value.byProject.get(projectId) : undefined) ??
			(path ? index.value.byPath.get(normalizedPath(path)) : undefined) ??
			NO_CHANGES,
		refreshSoon,
	}
}
