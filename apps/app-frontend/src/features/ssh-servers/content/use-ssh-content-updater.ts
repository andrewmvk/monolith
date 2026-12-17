import type { Labrinth } from '@modrinth/api-client'
import {
	type ContentItem,
	type ContentUpdaterModal,
	injectModrinthClient,
	type UpdateAllSelection,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import {
	computed,
	type ComputedRef,
	type MaybeRefOrGetter,
	nextTick,
	ref,
	type ShallowRef,
	toValue,
} from 'vue'

import { curseForgeVersionSource, isCurseForgeId } from '@/features/curseforge/adapters'
import { isModpackContentItem } from '@/features/modpack-history/pack-content'
import { updateSshContent } from '@/platform/app-lib/ssh-content/commands'
import type { SshUpdateItem } from '@/platform/app-lib/ssh-content/types'

import { useSshFailureNotifier } from '../error-messages'

function sortVersionsByPublishedDate(versions: Labrinth.Versions.v2.Version[]) {
	return [...versions].sort(
		(a, b) => new Date(b.date_published).getTime() - new Date(a.date_published).getTime(),
	)
}

/**
 * Updating content of a self-hosted server: the version picker for one item, switching an item
 * to another version, and updating many items at once. The versions of a project come from
 * Modrinth or CurseForge, and the progress of each update is shown on its row.
 */
export function useSshContentUpdater(options: {
	serverId: MaybeRefOrGetter<string>
	items: ComputedRef<ContentItem[]>
	isBusy: ComputedRef<boolean>
	/** The percent done of each update that is running, by path of the content. */
	progressByPath: ShallowRef<Record<string, number>>
	runOperation: <T>(run: (operationId: string) => Promise<T>) => Promise<T>
	reload: () => Promise<void>
	failureTitle: () => string
}) {
	const client = injectModrinthClient()
	const queryClient = useQueryClient()
	const notifyFailure = useSshFailureNotifier()

	const updaterModal = ref<InstanceType<typeof ContentUpdaterModal>>()
	const updatingProject = ref<ContentItem | null>(null)
	const loadingChangelog = ref(false)
	const updatingProjectId = computed(() => {
		const item = updatingProject.value
		return item && !item.external ? item.project.id : null
	})
	const versionsKey = computed(() => ['labrinth', 'versions', 'v2', updatingProjectId.value])
	const projectVersionsQuery = useQuery({
		queryKey: versionsKey,
		queryFn: () =>
			isCurseForgeId(updatingProjectId.value)
				? curseForgeVersionSource.getProjectVersions(updatingProjectId.value!)
				: client.labrinth.versions_v2.getProjectVersions(updatingProjectId.value!, {
						include_changelog: false,
					}),
		enabled: computed(() => !!updatingProjectId.value),
	})
	const updatingProjectVersions = computed(() =>
		sortVersionsByPublishedDate(projectVersionsQuery.data.value ?? []),
	)

	function resetUpdateState() {
		updatingProject.value = null
		loadingChangelog.value = false
	}

	async function runUpdate(updates: SshUpdateItem[], onProgress?: (completed: number) => void) {
		if (updates.length === 0) return
		const paths = updates.map((update) => update.path)
		options.progressByPath.value = {
			...options.progressByPath.value,
			...Object.fromEntries(paths.map((path) => [path, 0])),
		}
		try {
			await options.runOperation((operationId) =>
				updateSshContent(toValue(options.serverId), updates, operationId, (progress) => {
					onProgress?.(progress.files_done)
					const percent =
						progress.bytes_total > 0 ? (progress.bytes_done / progress.bytes_total) * 100 : 0
					options.progressByPath.value = {
						...options.progressByPath.value,
						...Object.fromEntries(paths.map((path) => [path, percent])),
					}
				}),
			)
		} catch (failure) {
			notifyFailure(options.failureTitle(), failure)
			throw failure
		} finally {
			options.progressByPath.value = Object.fromEntries(
				Object.entries(options.progressByPath.value).filter(([path]) => !paths.includes(path)),
			)
			void options.reload()
		}
	}

	async function showUpdater(item: ContentItem, versionId?: string, switchMode = false) {
		updatingProject.value = item
		loadingChangelog.value = false
		await nextTick()
		updaterModal.value?.show(versionId, switchMode ? { switchMode: true } : undefined)
	}

	async function updateItem(id: string) {
		const item = options.items.value.find((candidate) => candidate.id === id)
		if (!item?.has_update || item.external) return
		await showUpdater(item, item.update_version_id ?? undefined)
	}

	async function switchVersion(item: ContentItem) {
		if (item.external || !item.version?.id || isModpackContentItem(item)) return
		await showUpdater(item, item.version.id, true)
	}

	async function handleModalUpdate(selectedVersion: Labrinth.Versions.v2.Version) {
		const item = updatingProject.value
		if (!item || options.isBusy.value) return
		try {
			await runUpdate([{ path: item.id, version_id: selectedVersion.id }])
		} catch {
			return
		} finally {
			resetUpdateState()
		}
	}

	async function bulkUpdate(
		selections: UpdateAllSelection[],
		onProgress?: (completed: number) => void,
	) {
		if (options.isBusy.value) return
		const updates = selections.flatMap((selection) => {
			const item = options.items.value.find((candidate) => candidate.id === selection.id)
			if (!item?.has_update || item.external || item.installing) return []
			return [{ path: item.id, version_id: selection.version.id }]
		})
		await runUpdate(updates, onProgress)
	}

	/**
	 * Reads one version in full, with its changelog, and puts it in the list of the project's
	 * versions. The changelog is optional: a version can be chosen without it.
	 */
	async function loadChangelog(version: Labrinth.Versions.v2.Version) {
		const projectId = updatingProjectId.value
		if (!projectId || version.changelog || isCurseForgeId(version.id)) return
		try {
			const full = await client.labrinth.versions_v2.getVersion(version.id)
			queryClient.setQueryData(
				['labrinth', 'versions', 'v2', projectId],
				(old: Labrinth.Versions.v2.Version[] | undefined) =>
					old?.map((entry) => (entry.id === full.id ? full : entry)),
			)
		} catch {
			return
		}
	}

	async function handleVersionSelect(version: Labrinth.Versions.v2.Version) {
		if (version.changelog || isCurseForgeId(version.id)) return
		loadingChangelog.value = true
		try {
			await loadChangelog(version)
		} finally {
			loadingChangelog.value = false
		}
	}

	return {
		updaterModal,
		updatingProject,
		updatingProjectVersions,
		loadingVersions: computed(() => projectVersionsQuery.isLoading.value),
		loadingChangelog,
		updateItem: (id: string) => void updateItem(id),
		switchVersion: (item: ContentItem) => void switchVersion(item),
		bulkUpdate,
		handleModalUpdate,
		handleVersionSelect,
		handleVersionHover: loadChangelog,
		resetUpdateState,
	}
}
