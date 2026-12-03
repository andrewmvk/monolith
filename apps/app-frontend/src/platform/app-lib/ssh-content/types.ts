import type { Labrinth } from '@modrinth/api-client'

/**
 * Resource packs and shaders are only for players: they are kept on the server for the pack
 * players download, and the server never loads them.
 */
export type SshContentKind = 'mod' | 'plugin' | 'datapack' | 'resourcepack' | 'shader'

/**
 * Where content is meant to be used: `server` is active on the server only, `client` is in the
 * pack players download but not active on the server, and `both` is both.
 */
export type SshContentSide = 'server' | 'client' | 'both'

/**
 * `local` is what the server has and what is already known about it. `full` also hashes new and
 * changed files, identifies them on Modrinth and checks for updates; CurseForge is only asked about
 * files it was not asked about in the last hour. `refresh` is `full` that asks about all of them.
 */
export type SshContentListMode = 'local' | 'full' | 'refresh'

export interface SshContentProject {
	id: string
	slug: string | null
	title: string
	icon_url: string | null
	license: Labrinth.Projects.v2.Project['license']
	categories: string[]
	additional_categories: string[]
}

export interface SshContentVersion {
	id: string
	version_number: string
	file_name: string
	date_published: string | null
}

export interface SshContentOwner {
	id: string
	name: string
	avatar_url: string | null
	type: 'user' | 'organization'
}

/** One piece of content on a server. `path` is where its file is when active, and identifies it. */
export interface SshContentItem {
	path: string
	/** The file's name when it is active. */
	file_name: string
	kind: SshContentKind
	size: number
	/** Seconds since the Unix epoch. */
	modified: number
	side: SshContentSide
	/** The user chose the side, so it is not derived from the project. */
	side_locked: boolean
	/** Whether the content is switched on at all. */
	enabled: boolean
	/** Whether the file is active on the server. */
	server_enabled: boolean
	/** Whether the content is part of the pack players download. */
	player_enabled: boolean
	source: string
	/** The project the content is known as (`cf:` prefixed for CurseForge), even without a site answer. */
	project_id: string | null
	/** The projects the content needs, as its version said when it was installed. */
	requires: string[]
	project: SshContentProject | null
	version: SshContentVersion | null
	owner: SshContentOwner | null
	environment: Labrinth.Projects.v3.Environment | null
	has_update: boolean
	update_version_id: string | null
	/** What the file says about itself, for content that is not on Modrinth. */
	embedded_name: string | null
	embedded_version: string | null
	/** The file's own icon, as a data URL. */
	embedded_icon: string | null
	/** The content came with the modpack the server is linked to. */
	from_modpack: boolean
}

export interface SshContent {
	items: SshContentItem[]
	/** The folder of the world, where data packs live. */
	level_name: string
	revision: number
}

interface SshResolutionPreferences {
	game_versions?: string[]
	loaders?: string[]
}

export interface SshResolveRequest {
	project_id: string
	version_id?: string | null
	content_type: 'mod' | 'plugin' | 'datapack' | 'resourcepack' | 'shader' | 'modpack'
	selected?: SshResolutionPreferences
	existing_project_ids?: string[]
}

export interface SshResolvedContent {
	project_id: string
	version_id: string
	dependent_on_version_id: string | null
}

export interface SshResolvePlan {
	primary: SshResolvedContent
	dependencies: SshResolvedContent[]
}

export interface SshInstallItem {
	project_id: string
	version_id: string
	/** Install although a file that declares the same mod id is already there. */
	allow_duplicate?: boolean
}

export interface SshUpdateItem {
	/** The path of the content to update. */
	path: string
	version_id: string
}

/** One entry of the export tree, which follows the layout of the modpack. */
export interface SshPackExportCandidate {
	path: string
	type: 'directory' | 'file'
	size?: number
	modified?: number
	count?: number
	disabled: boolean
	defaultSelected: boolean
}

export interface SshPackExportRequest {
	/** Where to write the `.mrpack` on this computer. */
	destination: string
	/** Paths of the pack that are shared, as the export tree lists them. */
	included: string[]
	excluded: string[]
	name: string | null
	version_id: string | null
	summary: string | null
}

/** What a `.mrpack` holds, shown before it is imported. */
export interface SshPackPreview {
	name: string
	version_id: string
	summary: string | null
	game_version: string | null
	loader: string | null
	loader_version: string | null
	mods: number
	plugins: number
	datapacks: number
	resourcepacks: number
	shaders: number
	server_only: number
	client_only: number
	both: number
	/** Files that are not content, such as configuration. */
	files: number
}

export interface SshPackImportRequest {
	/** The `.mrpack` on this computer. */
	path: string
	/** Also copy files that are not content. Files that exist on the server are replaced. */
	include_files: boolean
}

/** What happens to the content a server has before a modpack is put on it. */
export type SshReplaceContent = 'keep' | 'modpack' | 'all'

export type SshModpackSource =
	| { type: 'modrinth'; project_id: string; version_id: string }
	| { type: 'curseforge'; project_id: string; version_id: string }
	| { type: 'file'; path: string }

export interface SshModpackInstallRequest {
	source: SshModpackSource
	replace: SshReplaceContent
	/** Also put the server jar of the pack's loader on the server, when that can be done. */
	install_server: boolean
}

/** Why a loader cannot be installed on a server from here. */
export type SshUnsupportedReason = 'needs_installer' | 'needs_build' | 'unknown'

export interface SshModpackInstallReport {
	name: string
	version_number: string | null
	game_version: string
	/** `vanilla` when the pack names no loader. */
	loader: string
	loader_version: string | null
	content: number
	files: number
	skipped: number
	/** Pieces of content that were removed first. */
	removed: number
	server_jar: string | null
	/** Set when the loader of the pack cannot be installed from here. */
	loader_unsupported: SshUnsupportedReason | null
	/** Files of a CurseForge pack that can only be downloaded from CurseForge, to add by hand. */
	manual_downloads: { name: string; url: string }[]
}

export interface SshPackImportReport {
	content: number
	files: number
	/** Entries of the pack that were left out because their path is not allowed. */
	skipped: number
}
