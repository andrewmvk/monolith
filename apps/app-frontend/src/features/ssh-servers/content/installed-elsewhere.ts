import type { SshContentItem } from '@/platform/app-lib/ssh-content/types'

/** What an installed item was matched by: where it came from and which project it is. */
interface InstalledMatch {
	source: string
	projectId: string | null
}

export type InstalledIndex = Map<string, InstalledMatch>

function normalize(text: string): string {
	return text.toLowerCase().replace(/[^a-z0-9]+/g, '')
}

function slugKey(slug: string) {
	return `slug:${normalize(slug)}`
}

function titleAuthorKey(title: string, author: string) {
	return `title:${normalize(title)}|${normalize(author)}`
}

/**
 * Indexes the installed content once by slug and by title with author, so each card in the browse
 * list is one lookup instead of a scan. Modrinth and CurseForge give one mod different ids, so
 * these are the only signals the list has; they can be wrong, so callers use them as a hint only.
 */
export function buildInstalledIndex(items: SshContentItem[]): InstalledIndex {
	const index: InstalledIndex = new Map()
	for (const item of items) {
		const project = item.project
		if (!project) continue
		const match = { source: item.source, projectId: item.project_id }
		if (project.slug) index.set(slugKey(project.slug), match)
		if (item.owner?.name) index.set(titleAuthorKey(project.title, item.owner.name), match)
	}
	return index
}

interface BrowseHitIdentity {
	project_id: string
	slug?: string | null
	title?: string | null
	author?: string | null
}

/** The installed content a search result looks like, when it is installed under another project. */
export function findInstalledElsewhere(
	index: InstalledIndex,
	hit: BrowseHitIdentity,
): InstalledMatch | null {
	if (index.size === 0) return null
	const candidates = [
		hit.slug ? index.get(slugKey(hit.slug)) : undefined,
		hit.title && hit.author ? index.get(titleAuthorKey(hit.title, hit.author)) : undefined,
	]
	return candidates.find((match) => match && match.projectId !== hit.project_id) ?? null
}
