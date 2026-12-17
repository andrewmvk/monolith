import type { Labrinth } from '@modrinth/api-client'
import {
	type ContentDependencyChain,
	type ContentItem,
	type DependencyNode,
	isClientOnlyEnvironment,
	resolveDependencyChain,
	structurallyEqual,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, toValue } from 'vue'

import { get_version_many } from '@/helpers/cache.js'
import type {
	ContentRelationEntries,
	RelationEntry,
} from '@/shared/components/content-relations/types'
import { NO_RELATION_ENTRIES } from '@/shared/components/content-relations/types'

type RequiredByVersion = Record<string, { projects: string[]; versions: string[] }>

interface Options {
	items: MaybeRefOrGetter<ContentItem[]>
	/** The id of an item's row in the content table. */
	itemId: (item: ContentItem) => string
	/** Hosted servers keep their own dependency handling. */
	enabled: MaybeRefOrGetter<boolean>
	/** Invited instances keep content that only the player runs apart from the rest. */
	invited: MaybeRefOrGetter<boolean>
	canToggle: (item: ContentItem) => boolean
	canDelete: (item: ContentItem) => boolean
}

const titleCollator = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true })

function requiredBy(versions: Labrinth.Versions.v2.Version[]): RequiredByVersion {
	return Object.fromEntries(
		versions.map((version) => {
			const required = (version.dependencies ?? []).filter(
				(dependency) => dependency.dependency_type === 'required',
			)
			return [
				version.id,
				{
					projects: required.flatMap((dependency) =>
						dependency.project_id ? [dependency.project_id] : [],
					),
					versions: required.flatMap((dependency) =>
						'version_id' in dependency && dependency.version_id ? [dependency.version_id] : [],
					),
				},
			]
		}),
	)
}

/**
 * How the content of an instance needs each other, from the dependencies of the version of every
 * item. It feeds the rows' relation pills and the chain of changes when something that others need
 * is switched off or removed.
 */
export function useInstanceContentDependencies(options: Options) {
	const queryClient = useQueryClient()

	const versionIds = computed(() =>
		[
			...new Set(
				toValue(options.items)
					.map((item) => item.version?.id)
					.filter((id): id is string => !!id),
			),
		].sort(),
	)

	const queryOptions = computed(() => ({
		queryKey: ['content-dependencies', 'versions', versionIds.value] as const,
		queryFn: async () => {
			const versions = (await get_version_many(versionIds.value)) as
				| Labrinth.Versions.v2.Version[]
				| null
			return requiredBy(versions ?? [])
		},
		enabled: toValue(options.enabled) && versionIds.value.length > 0,
		staleTime: Infinity,
		networkMode: 'always' as const,
	}))
	const query = useQuery(queryOptions)

	function nodesOf(
		items: ContentItem[],
		data: RequiredByVersion,
		canChange: (item: ContentItem) => boolean,
	): DependencyNode[] {
		const invited = toValue(options.invited)
		const byProject = new Map<string, string[]>()
		const byVersion = new Map<string, string[]>()
		for (const item of items) {
			const id = options.itemId(item)
			if (item.project?.id)
				byProject.set(item.project.id, [...(byProject.get(item.project.id) ?? []), id])
			if (item.version?.id)
				byVersion.set(item.version.id, [...(byVersion.get(item.version.id) ?? []), id])
		}
		return items.map((item) => {
			const links = item.version?.id ? data[item.version.id] : undefined
			const requires = [
				...(links?.projects ?? []).flatMap((project) => byProject.get(project) ?? []),
				...(links?.versions ?? []).flatMap((version) => byVersion.get(version) ?? []),
			]
			return {
				id: options.itemId(item),
				enabled: item.enabled,
				requires,
				changeable: canChange(item),
				group: invited
					? isClientOnlyEnvironment(item.environment)
						? 'client'
						: 'common'
					: undefined,
			}
		})
	}

	async function getDependencyChain(
		changing: ContentItem[],
		action: 'disable' | 'remove',
	): Promise<ContentDependencyChain | null> {
		if (!toValue(options.enabled) || versionIds.value.length === 0) return null
		const data = await queryClient.ensureQueryData(queryOptions.value)
		const items = toValue(options.items)
		const nodes = nodesOf(items, data, action === 'remove' ? options.canDelete : options.canToggle)
		const chain = resolveDependencyChain(nodes, changing.map(options.itemId), action)
		const byId = new Map(items.map((item) => [options.itemId(item), item]))
		const resolve = (ids: string[]) =>
			ids.flatMap((id) => {
				const item = byId.get(id)
				return item ? [item] : []
			})
		const dependents = resolve(chain.dependents)
		const orphans = resolve(chain.orphans)
		return dependents.length > 0 || orphans.length > 0 ? { dependents, orphans } : null
	}

	let previousRelations = new Map<string, ContentRelationEntries>()
	const relations = computed(() => {
		const entries = new Map<string, ContentRelationEntries>()
		const data = query.data.value
		if (!data) return entries
		const items = toValue(options.items)
		const nodes = nodesOf(items, data, () => true)
		const byId = new Map(items.map((item) => [options.itemId(item), item]))
		const entryOf = (id: string): RelationEntry | null => {
			const item = byId.get(id)
			if (!item) return null
			return {
				path: id,
				title: item.project?.title ?? item.file_name,
				iconUrl: item.project?.icon_url ?? undefined,
				enabled: item.enabled,
			}
		}
		const relationsOf = (id: string) => {
			const found = entries.get(id) ?? { requiredBy: [], requires: [] }
			entries.set(id, found)
			return found
		}
		for (const node of nodes) {
			for (const requirement of new Set(node.requires)) {
				if (requirement === node.id) continue
				const needing = entryOf(node.id)
				const needed = entryOf(requirement)
				if (!needing || !needed) continue
				relationsOf(node.id).requires.push(needed)
				relationsOf(requirement).requiredBy.push(needing)
			}
		}
		for (const found of entries.values()) {
			found.requires.sort((a, b) => titleCollator.compare(a.title, b.title))
			found.requiredBy.sort((a, b) => titleCollator.compare(a.title, b.title))
		}
		for (const [id, found] of entries) {
			const before = previousRelations.get(id)
			if (before && structurallyEqual(before, found)) entries.set(id, before)
		}
		previousRelations = entries
		return entries
	})

	function relationEntriesOf(id: string) {
		return relations.value.get(id) ?? NO_RELATION_ENTRIES
	}

	return { getDependencyChain, relationEntriesOf }
}
