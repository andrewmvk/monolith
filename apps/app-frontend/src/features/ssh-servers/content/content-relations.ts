import type { SshContentItem } from '@/platform/app-lib/ssh-content/types'
import type { RelationEntry } from '@/shared/components/content-relations/types'

export interface ContentRelations {
	requiredBy: SshContentItem[]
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

export function buildContentRelations(items: SshContentItem[]): Map<string, ContentRelations> {
	const byProject = new Map<string, SshContentItem[]>()
	for (const item of items) {
		for (const projectId of [item.project_id, item.alias_project_id]) {
			if (!projectId) continue
			const sameProject = byProject.get(projectId)
			if (sameProject) sameProject.push(item)
			else byProject.set(projectId, [item])
		}
	}

	const relations = new Map<string, ContentRelations>(
		items.map((item) => [item.path, { requiredBy: [], requires: [] }]),
	)
	for (const item of items) {
		const targets = new Set(item.requires.flatMap((projectId) => byProject.get(projectId) ?? []))
		for (const target of targets) {
			if (target.path === item.path) continue
			relations.get(item.path)?.requires.push(target)
			relations.get(target.path)?.requiredBy.push(item)
		}
	}
	return relations
}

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
