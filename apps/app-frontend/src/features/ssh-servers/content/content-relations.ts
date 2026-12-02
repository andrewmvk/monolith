import type { SshContentItem } from '@/platform/app-lib/ssh-content/types'

/** The installed content a piece of content is tied to, from what was recorded when it was installed. */
export interface ContentRelations {
	/** Installed content that needs this one. */
	requiredBy: SshContentItem[]
	/** Installed content this one needs. */
	requires: SshContentItem[]
}

/** The sides of the server an item stops running on because of a change. */
export interface ContentSideLoss {
	item: SshContentItem
	server: boolean
	player: boolean
}

/** One installed item as the relation lists show it. */
export interface RelationEntry {
	/** The item's path, which is the row id in the content table. */
	path: string
	title: string
	iconUrl: string | undefined
	enabled: boolean
	/** Whether the content table has a row for it. Modpack content is not listed while a pack is linked. */
	listed: boolean
}

/** The linked installed content of one item, as lists ordered by title. */
export interface ContentRelationEntries {
	requiredBy: RelationEntry[]
	requires: RelationEntry[]
}

export const NO_RELATION_ENTRIES: ContentRelationEntries = { requiredBy: [], requires: [] }

const titleCollator = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true })

export function nameFromFile(fileName: string) {
	const dot = fileName.lastIndexOf('.')
	return dot > 0 ? fileName.slice(0, dot) : fileName
}

export function contentItemTitle(item: SshContentItem) {
	return item.project?.title ?? item.embedded_name ?? nameFromFile(item.file_name)
}

/**
 * Links every installed item with the installed items it needs and the ones that need it, by
 * `project_id` and `requires`. It is one pass over the list, so rows can look their links up.
 */
export function buildContentRelations(items: SshContentItem[]): Map<string, ContentRelations> {
	const byProject = new Map<string, SshContentItem[]>()
	for (const item of items) {
		if (!item.project_id) continue
		const sameProject = byProject.get(item.project_id)
		if (sameProject) sameProject.push(item)
		else byProject.set(item.project_id, [item])
	}

	const relations = new Map<string, ContentRelations>(
		items.map((item) => [item.path, { requiredBy: [], requires: [] }]),
	)
	for (const item of items) {
		for (const projectId of new Set(item.requires)) {
			for (const target of byProject.get(projectId) ?? []) {
				if (target.path === item.path) continue
				relations.get(item.path)?.requires.push(target)
				relations.get(target.path)?.requiredBy.push(item)
			}
		}
	}
	return relations
}

/** Removing an item, deleting or switching it off, takes it off every side it runs on. */
export function lossOfAllSides(item: SshContentItem): ContentSideLoss {
	return { item, server: item.server_enabled, player: item.player_enabled }
}

/**
 * The installed content that still runs on a side an item is taken off and needs that item. Items
 * that are part of the same change do not count, because they stop running together.
 */
export function affectedDependents(
	relations: Map<string, ContentRelations>,
	losses: ContentSideLoss[],
): SshContentItem[] {
	const changing = new Set(losses.map((loss) => loss.item.path))
	const affected = new Map<string, SshContentItem>()
	for (const loss of losses) {
		for (const dependent of relations.get(loss.item.path)?.requiredBy ?? []) {
			if (changing.has(dependent.path)) continue
			const runsOnLostSide =
				(loss.server && dependent.server_enabled) || (loss.player && dependent.player_enabled)
			if (runsOnLostSide) affected.set(dependent.path, dependent)
		}
	}
	return [...affected.values()]
}

/** Turns items into list entries without repeats, ordered by title so long lists can be scanned. */
export function toRelationEntries(
	items: SshContentItem[],
	listedPaths: ReadonlySet<string>,
): RelationEntry[] {
	const unique = new Map(items.map((item) => [item.path, item]))
	return [...unique.values()]
		.map((item) => ({
			path: item.path,
			title: contentItemTitle(item),
			iconUrl: item.project?.icon_url ?? item.embedded_icon ?? undefined,
			enabled: item.enabled,
			listed: listedPaths.has(item.path),
		}))
		.sort((a, b) => titleCollator.compare(a.title, b.title))
}
