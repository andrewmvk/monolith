import type { Labrinth } from '@modrinth/api-client'

export type SshContentKind = 'mod' | 'plugin' | 'datapack' | 'resourcepack' | 'shader'

export type SshContentSide = 'server' | 'client' | 'both'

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

export interface SshContentItem {
	path: string
	file_name: string
	kind: SshContentKind
	size: number
	modified: number
	side: SshContentSide
	side_locked: boolean
	enabled: boolean
	server_enabled: boolean
	player_enabled: boolean
	source: string
	project_id: string | null
	alias_project_id: string | null
	requires: string[]
	project: SshContentProject | null
	version: SshContentVersion | null
	owner: SshContentOwner | null
	environment: Labrinth.Projects.v3.Environment | null
	has_update: boolean
	update_version_id: string | null
	embedded_name: string | null
	embedded_version: string | null
	embedded_icon: string | null
	from_modpack: boolean
}

export interface SshContent {
	items: SshContentItem[]
	modpack: SshContentModpack | null
}

export interface SshContentModpack {
	name: string
	version: string | null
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
	allow_duplicate?: boolean
}

export interface SshUpdateItem {
	path: string
	version_id: string
}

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
	destination: string
	included: string[]
	excluded: string[]
	name: string | null
	version_id: string | null
	summary: string | null
}

export interface SshPackPreview {
	name: string
	version_id: string
	game_version: string | null
	loader: string | null
	mods: number
	plugins: number
	datapacks: number
	resourcepacks: number
	shaders: number
}

export type SshModpackSource =
	| { type: 'modrinth'; project_id: string; version_id: string }
	| { type: 'curseforge'; project_id: string; version_id: string }
	| { type: 'file'; path: string }

export interface SshModpackInstallRequest {
	source: SshModpackSource
	install_server: boolean
}

export type SshUnsupportedReason = 'needs_build' | 'not_offered' | 'unknown'

export interface SshModpackInstallReport {
	name: string
	game_version: string
	loader: string
	loader_version: string | null
	content: number
	files: number
	server_jar: string | null
	installer_jar: string | null
	start_script: boolean
	backup: string | null
	loader_unsupported: SshUnsupportedReason | null
	manual_downloads: { name: string; url: string }[]
}
