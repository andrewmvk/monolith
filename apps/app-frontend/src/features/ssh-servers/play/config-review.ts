import type { FileItem } from '@modrinth/ui'

import type { ConfigCandidate } from '@/platform/app-lib/server-invites/types'

export function isEligible(file: ConfigCandidate): boolean {
	return file.eligibility === 'ok'
}

function fileItem(file: ConfigCandidate, name: string): FileItem {
	return { name, type: 'file', path: file.path, size: file.size, modified: 0, created: 0 }
}

export function flatItems(files: ConfigCandidate[]): FileItem[] {
	return files.map((file) => fileItem(file, file.path))
}

export function folderItems(files: ConfigCandidate[], folder: string): FileItem[] {
	const prefix = folder ? `${folder}/` : ''
	const folders = new Map<string, Set<string>>()
	const items: FileItem[] = []
	for (const file of files) {
		if (!file.path.startsWith(prefix)) continue
		const rest = file.path.slice(prefix.length)
		const slash = rest.indexOf('/')
		if (slash === -1) {
			items.push(fileItem(file, rest))
			continue
		}
		const name = rest.slice(0, slash)
		const children = folders.get(name) ?? new Set<string>()
		children.add(rest.slice(slash + 1).split('/')[0])
		folders.set(name, children)
	}
	for (const [name, children] of folders) {
		items.push({
			name,
			type: 'directory',
			path: `${prefix}${name}`,
			count: children.size,
			modified: 0,
			created: 0,
		})
	}
	return items
}

export function eligiblePathsOf(files: ConfigCandidate[], rows: FileItem[]): string[] {
	const paths: string[] = []
	for (const row of rows) {
		if (row.type === 'directory') {
			const prefix = `${row.path}/`
			for (const file of files) {
				if (isEligible(file) && file.path.startsWith(prefix)) paths.push(file.path)
			}
		} else if (files.some((file) => file.path === row.path && isEligible(file))) {
			paths.push(row.path)
		}
	}
	return paths
}

interface FolderStat {
	total: number
	selected: number
	isNew: number
}

export function folderStats(
	files: ConfigCandidate[],
	selected: ReadonlySet<string>,
): Map<string, FolderStat> {
	const stats = new Map<string, FolderStat>()
	for (const file of files) {
		if (!isEligible(file)) continue
		const segments = file.path.split('/')
		for (let end = 1; end < segments.length; end++) {
			const folder = segments.slice(0, end).join('/')
			const stat = stats.get(folder) ?? { total: 0, selected: 0, isNew: 0 }
			stat.total++
			if (selected.has(file.path)) stat.selected++
			if (file.is_new) stat.isNew++
			stats.set(folder, stat)
		}
	}
	return stats
}

export function withSelection(
	selected: ReadonlySet<string>,
	paths: string[],
	select: boolean,
): Set<string> {
	const next = new Set(selected)
	for (const path of paths) {
		if (select) next.add(path)
		else next.delete(path)
	}
	return next
}

export function matchesFilters(
	file: ConfigCandidate,
	filters: string[],
	selected: boolean,
): boolean {
	if (filters.length === 0) return true
	return filters.some((filter) => {
		switch (filter) {
			case 'new':
				return file.is_new
			case 'selected':
				return selected
			default:
				return false
		}
	})
}
