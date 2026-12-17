import type { Labrinth } from '@modrinth/api-client'
import type { RouteLocationNormalized } from 'vue-router'

import type { PackLocationCurseForge } from '@/helpers/install'
import {
	getCurseForgeFiles,
	getCurseForgeFilesByIds,
	getCurseForgeProject,
} from '@/platform/app-lib/curseforge/commands'
import {
	CURSEFORGE_ID_PREFIX,
	type CurseForgeFile,
	type CurseForgeProject,
	type CurseForgeProjectType,
} from '@/platform/app-lib/curseforge/types'

export type ContentSource = 'modrinth' | 'curseforge'

/** Whether an id is one of a CurseForge project or file rather than a Modrinth one. */
export function isCurseForgeId(id: string | null | undefined): boolean {
	return !!id && id.startsWith(CURSEFORGE_ID_PREFIX)
}

/** The number in a `cf:123` id. */
function curseForgeNumber(id: string): number {
	return Number(id.slice(CURSEFORGE_ID_PREFIX.length))
}

export function curseForgeProjectPath(projectId: string): string {
	return `/curseforge/project/${curseForgeNumber(projectId)}`
}

/** The in-app page of a project from either source, given its id and the slug or id to show. */
export function projectPagePath(projectId: string, slugOrId: string = projectId): string {
	return isCurseForgeId(projectId) ? curseForgeProjectPath(projectId) : `/project/${slugOrId}`
}

/** Sends `/project/cf:123` links, which no Modrinth project has, to the CurseForge project page. */
export function redirectToCurseForgeProject(
	to: Pick<RouteLocationNormalized, 'params' | 'query' | 'hash'>,
) {
	const id = Array.isArray(to.params.id) ? to.params.id[0] : to.params.id
	return {
		path: curseForgeProjectPath(id),
		query: to.query,
		hash: to.hash,
	}
}

const WEBSITE_SEGMENTS: Record<CurseForgeProjectType, string> = {
	mod: 'mc-mods',
	modpack: 'modpacks',
	resourcepack: 'texture-packs',
	shader: 'shaders',
	datapack: 'data-packs',
	plugin: 'bukkit-plugins',
}

/** The page of a project on the CurseForge website. */
export function curseForgeWebUrl(slug: string, projectType: string): string {
	const segment = WEBSITE_SEGMENTS[projectType as CurseForgeProjectType] ?? 'mc-mods'
	return `https://www.curseforge.com/minecraft/${segment}/${slug}`
}

const CURSEFORGE_PROJECT_TYPES: CurseForgeProjectType[] = [
	'mod',
	'modpack',
	'resourcepack',
	'shader',
	'datapack',
	'plugin',
]

export function toCurseForgeProjectType(value: string): CurseForgeProjectType | null {
	return CURSEFORGE_PROJECT_TYPES.includes(value as CurseForgeProjectType)
		? (value as CurseForgeProjectType)
		: null
}

/** A CurseForge project in the shape of the search results the browse page shows. */
export function toSearchHit(
	project: CurseForgeProject,
	projectType: CurseForgeProjectType,
): Labrinth.Search.v3.ResultSearchProject {
	const categories = project.categories.map((category) => category.slug)
	return {
		project_id: project.id,
		project_types: [project.project_type ?? projectType],
		all_project_types: [project.project_type ?? projectType],
		slug: project.slug,
		author: project.author,
		author_id: null,
		organization: null,
		organization_id: null,
		name: project.name,
		summary: project.summary,
		categories,
		display_categories: categories,
		downloads: project.downloads,
		follows: project.likes,
		icon_url: project.icon_url,
		date_created: project.date_created ?? new Date(0).toISOString(),
		date_modified: project.date_modified ?? new Date(0).toISOString(),
		license: '',
		gallery: [],
		featured_gallery: null,
		color: null,
		loaders: project.loaders,
		project_loader_fields: {},
		disclosure_types: [],
	}
}

/**
 * A Modrinth project with the fields the shared project components read, for a CurseForge project.
 * CurseForge has no data for most of the other fields, so they stay empty.
 */
export function toProjectStub(
	fields: Partial<Labrinth.Projects.v2.Project> & Pick<Labrinth.Projects.v2.Project, 'id'>,
): Labrinth.Projects.v2.Project {
	return {
		slug: '',
		project_type: 'mod',
		actualProjectType: 'mod',
		team: '',
		organization: null,
		title: '',
		description: '',
		body: '',
		published: '',
		updated: '',
		status: 'approved',
		license: { id: '', name: '' },
		client_side: 'unknown',
		server_side: 'unknown',
		downloads: 0,
		followers: 0,
		categories: [],
		additional_categories: [],
		game_versions: [],
		loaders: [],
		versions: [],
		thread_id: '',
		monetization_status: 'monetized',
		...fields,
	}
}

/** A CurseForge file in the shape the browse install logic picks versions from. */
export function toInstallVersion(file: CurseForgeFile): Labrinth.Versions.v2.Version {
	return {
		id: file.id,
		project_id: file.project_id,
		author_id: '',
		featured: false,
		name: file.name,
		version_number: file.name,
		changelog: '',
		date_published: file.date_published ?? new Date(0).toISOString(),
		downloads: file.downloads,
		version_type: file.release_type,
		status: 'listed',
		files: [],
		dependencies: file.dependencies.map((dependency) => ({
			project_id: dependency.project_id,
			dependency_type: dependency.dependency_type,
		})),
		game_versions: file.game_versions,
		loaders: file.loaders,
	}
}

/** A CurseForge project in the shape the install flows read projects in. */
function toInstallProject(project: CurseForgeProject): Labrinth.Projects.v2.Project {
	return toProjectStub({
		id: project.id,
		slug: project.slug,
		title: project.name,
		description: project.summary,
		icon_url: project.icon_url,
		raw_icon_url: project.icon_url,
		project_type: project.project_type ?? 'mod',
		actualProjectType: project.project_type ?? 'mod',
		downloads: project.downloads,
		followers: project.likes,
		categories: project.categories.map((category) => category.slug),
	})
}

/**
 * Reads the projects and versions of CurseForge for the flows that install and update content,
 * which read those of Modrinth when an id is not one of CurseForge.
 */
export const curseForgeVersionSource = {
	handles: isCurseForgeId,
	async getProject(projectId: string) {
		return toInstallProject(await getCurseForgeProject(projectId))
	},
	async getProjectVersions(projectId: string) {
		const files = await getCurseForgeFiles(projectId)
		return files.map(toInstallVersion)
	},
	async getVersions(versionIds: string[]) {
		const files = await getCurseForgeFilesByIds(versionIds)
		return files.map(toInstallVersion)
	},
	modpackLocation(
		project: Pick<Labrinth.Projects.v2.Project, 'id' | 'title' | 'raw_icon_url'>,
		versionId: string,
	): PackLocationCurseForge {
		return {
			type: 'fromCurseForge',
			project_id: project.id,
			version_id: versionId,
			title: project.title,
			icon_url: project.raw_icon_url,
		}
	},
}
