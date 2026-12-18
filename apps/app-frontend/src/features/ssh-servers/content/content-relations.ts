import type { SshContentItem } from '@/platform/app-lib/ssh-content/types'
import type { RelationEntry } from '@/shared/components/content-relations/types'

/** The installed content a piece of content is tied to, from what was recorded when it was installed. */
export interface ContentRelations {
	/** Installed content that needs this one. */
	requiredBy: SshContentItem[]
	/** Installed content this one needs. */
	requires: SshContentItem[]
}

const titleCollator = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true })

export function nameFromFile(fileName: string) {
	const dot = fileName.lastIndexOf('.')
	return dot > 0 ? fileName.slice(0, dot) : fileName
}

function contentItemTitle(item: SshContentItem) {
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

/** Turns items into list entries without repeats, ordered by title so long lists can be scanned. */
export function toRelationEntries(items: SshContentItem[]): RelationEntry[] {
	const unique = new Map(items.map((item) => [item.path, item]))
	return [...unique.values()]
		.map((item) => ({
			path: item.path,
			title: contentItemTitle(item),
			iconUrl: item.project?.icon_url ?? item.embedded_icon ?? undefined,
			enabled: item.enabled,
		}))
		.sort((a, b) => titleCollator.compare(a.title, b.title))
}
