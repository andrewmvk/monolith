/** A file an invite puts in the instance of a player. */
export interface InviteFile {
	/** Where the file ends up, relative to the instance. */
	path: string
	file_name: string
	/** `mod`, `datapack`, `resourcepack` or `shader`; configuration and other files have none. */
	kind: string | null
	size: number
	sha512: string
	/** The host a linked file is downloaded from. Files the invite carries have none. */
	host: string | null
	embedded: boolean
}

/** A CurseForge file that its author does not allow to be downloaded from elsewhere. */
export interface InviteLinkedItem {
	source: string
	path: string
	name: string
	project_id: string | null
	version_id: string | null
	url: string | null
	page_url: string | null
	sha1: string | null
	sha512: string | null
	size: number
	side: string
}

export type InviteDiffKind =
	| 'added'
	| 'removed'
	| 'updated'
	| 'config_files_updated'
	| 'game_version_updated'
	| 'loader_updated'

export interface InviteDiff {
	kind: InviteDiffKind
	file_name: string | null
	current_version_name: string | null
	new_version_name: string | null
	file_count: number | null
	file_names: string[] | null
	external: boolean
	/** Added because another file of the same change needs it. */
	dependency: boolean
}

/** What the player is shown before an invite is installed. */
export interface InvitePreview {
	/** The copy of the invite the app owns, which is what gets installed. An update has none until it is prepared. */
	staged_path: string | null
	invite_id: string
	server_name: string
	address: string
	revision: number
	game_version: string | null
	loader: string | null
	loader_version: string | null
	files: InviteFile[]
	manual: InviteLinkedItem[]
	/** The instance this invite was installed as before, if it was. */
	instance_id: string | null
	installed_revision: number | null
	diffs: InviteDiff[]
}

/** An invite that was installed. */
export interface InviteLink {
	invite_id: string
	instance_id: string
	server_name: string
	address: string
	service_id: string | null
	revision: number
	auto_update: boolean
	config_pending: string[]
}

export interface InviteUpdate {
	revision: number
	preview: InvitePreview
	config: ConfigPlan | null
}

/** What a look at the update link found. `latest_revision` is `null` when the link was not read. */
export interface InviteCheck {
	latest_revision: number | null
	update: InviteUpdate | null
}

type ConfigChangeKind = 'added' | 'changed' | 'removed'

/** Why a file the update wants to change is a conflict. */
export type ConfigConflictReason = 'edited' | 'kept' | 'existing' | 'waiting'

export interface ConfigChange {
	path: string
	kind: ConfigChangeKind
	size: number
	conflict: boolean
	reason: ConfigConflictReason | null
	kept: boolean
}

export interface ConfigPlan {
	bundle: string
	changes: ConfigChange[]
}

export interface ConfigChoices {
	use_owner: string[]
	keep_mine: string[]
}

export interface ConfigReport {
	written: number
	deleted: number
	kept: number
	pending: number
	failed: number
	skipped: number
}

type ConfigEligibility = 'ok' | 'too_large' | 'not_text' | 'unreadable'

export interface ConfigCandidate {
	path: string
	size: number
	eligibility: ConfigEligibility
	selected: boolean
	is_new: boolean
}

export interface ConfigReview {
	files: ConfigCandidate[]
	reviewed_before: boolean
	truncated: boolean
}

/** Where the Play tab of a server stands: what is published against what the server has now. */
export interface InviteState {
	content_revision: number
	published_revision: number | null
	service_configured: boolean
	config_selected: number
	config_reviewed: boolean
}

export interface PublishReport {
	revision: number
	config_files: number
}
