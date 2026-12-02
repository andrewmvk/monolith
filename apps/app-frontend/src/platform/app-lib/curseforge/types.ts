/** A project or file of CurseForge carries this prefix in its id, such as `cf:123`. */
export const CURSEFORGE_ID_PREFIX = 'cf:'

export type CurseForgeProjectType =
	| 'mod'
	| 'modpack'
	| 'resourcepack'
	| 'shader'
	| 'datapack'
	| 'plugin'

export type CurseForgeEnvironment = 'client' | 'server' | 'both'

/** The environment a search is narrowed to; the "only" ones leave out projects for both sides. */
export type CurseForgeEnvironmentFilter = CurseForgeEnvironment | 'client_only' | 'server_only'

export interface CurseForgeCategory {
	id: number
	name: string
	slug: string
	icon_url: string | null
	parent_id: number | null
}

export interface CurseForgeAuthor {
	name: string
	url: string | null
}

export interface CurseForgeScreenshot {
	title: string
	url: string
	thumbnail_url: string | null
}

export interface CurseForgeProject {
	/** The prefixed id, `cf:123`. */
	id: string
	mod_id: number
	slug: string
	name: string
	summary: string
	project_type: CurseForgeProjectType | null
	icon_url: string | null
	author: string
	authors: CurseForgeAuthor[]
	downloads: number
	likes: number
	categories: CurseForgeCategory[]
	loaders: string[]
	game_versions: string[]
	date_created: string | null
	date_modified: string | null
	website_url: string
	source_url: string | null
	issues_url: string | null
	wiki_url: string | null
	allow_distribution: boolean
	screenshots: CurseForgeScreenshot[]
	/** The sides the latest files say the project is for, when any of them lists Client or Server. */
	environment: CurseForgeEnvironment | null
}

export type CurseForgeReleaseType = 'release' | 'beta' | 'alpha'

export interface CurseForgeDependency {
	project_id: string
	dependency_type: 'required' | 'optional' | 'incompatible' | 'embedded'
}

export interface CurseForgeFile {
	/** The prefixed id, `cf:456`. */
	id: string
	file_id: number
	project_id: string
	name: string
	file_name: string
	release_type: CurseForgeReleaseType
	date_published: string | null
	size: number
	downloads: number
	game_versions: string[]
	loaders: string[]
	dependencies: CurseForgeDependency[]
	sha1: string | null
	website_url: string
	/** The listing gives no download address, so the file may have to be downloaded by hand. */
	manual_download: boolean
}

export interface CurseForgeSearchRequest {
	project_type: CurseForgeProjectType
	query?: string
	category_ids?: number[]
	game_versions?: string[]
	loaders?: string[]
	environment?: CurseForgeEnvironmentFilter
	sort?: string
	offset?: number
	limit?: number
}

export interface CurseForgeSearchResult {
	hits: CurseForgeProject[]
	total_hits: number
	offset: number
	limit: number
}

/** A file whose author only allows downloading it from CurseForge. */
export interface CurseForgeManualDownload {
	name: string
	url: string
}

/** A modpack ready to be installed as an instance, with every file it lists downloaded. */
export interface PreparedCurseForgeModpack {
	/** The pack, to install with the install-from-file command. */
	path: string
	name: string
	version: string | null
	game_version: string
	loader: string | null
	manual_downloads: CurseForgeManualDownload[]
}
