import type { InstallJobSnapshot } from '@/generated/app-events/InstallJobSnapshot'

import type { SshModpackInstallReport, SshModpackSource } from '../ssh-content/types'

export type ModpackOwnerKind = 'instance' | 'ssh_server'

export interface ModpackOwner {
	kind: ModpackOwnerKind
	id: string
}

export type ModpackSourceKind = 'modrinth' | 'curseforge' | 'file'

export type ModpackUpdateMode = 'manual' | 'automatic'

export type ModpackUpdateSource = SshModpackSource

export type ModpackUpdateTrigger = 'manual' | 'automatic'

export interface ModpackIdentity {
	source: ModpackSourceKind
	project_id: string | null
	pack_name: string
}

export interface ModpackVersionInfo {
	version_key: string
	label: string | null
	game_version: string | null
	loader: string | null
	loader_version: string | null
}

export type RecordArea = 'content' | 'file' | 'config'

export type RecordKind =
	| 'content_added'
	| 'content_removed'
	| 'content_disabled'
	| 'content_enabled'
	| 'content_side_changed'
	| 'file_added'
	| 'file_removed'
	| 'file_edited'
	| 'config_key_changed'
	| 'config_lines_changed'

export type NotApplicableReason = 'target_removed_by_pack'

export type ConfigChange = 'set' | 'added' | 'removed'

export type RecordValue =
	| { text: { text: string; truncated: boolean } }
	| { masked: { fingerprint: string } }

export interface RecordDetail {
	masked: boolean
	unparsable: boolean
	dependency: boolean
	disabled: boolean
	line_start: number | null
	line_end: number | null
}

export interface ModpackRecord {
	id: string
	history_id: string
	kind: RecordKind
	area: RecordArea
	target_key: string
	path: string
	key_path: string | null
	change: ConfigChange | null
	label: string
	before: RecordValue | null
	after: RecordValue | null
	detail: RecordDetail
	first_seen: number
	modified: number
}

export interface ModpackHistorySummary {
	id: string
	identity: ModpackIdentity
	active: boolean
	update_mode: ModpackUpdateMode
	version: ModpackVersionInfo | null
	baseline_complete: boolean
	baseline_missing: boolean
	created: number
	modified: number
}

export interface ModpackHistory {
	summary: ModpackHistorySummary
	records: ModpackRecord[]
}

export interface ModpackOwnerHistory {
	current: ModpackHistory | null
}

export interface ModpackAvailableUpdate {
	project_id: string
	version_id: string
	version_label: string
}

export interface ModpackUpdateCheck {
	source: ModpackSourceKind
	installed_version: string | null
	available: ModpackAvailableUpdate | null
}

export type ModpackChoice = 'mine' | 'theirs'

export type ModpackChoices = Record<string, ModpackChoice>

export interface PlanDisplayValue {
	text: string | null
	masked: boolean
	truncated: boolean
}

export type PackChange = 'added' | 'updated' | 'removed'

export type PlanItemKind = PackChange | RecordKind

export type PlanOutcome =
	| 'pack_added'
	| 'pack_updated'
	| 'pack_removed'
	| 'your_change_reapplied'
	| 'your_change_kept'
	| 'your_removal_kept'
	| 'superseded'

export interface PlanItem {
	id: string
	area: RecordArea
	kind: PlanItemKind
	target_key: string
	path: string
	key_path: string | null
	label: string
	base: PlanDisplayValue | null
	theirs: PlanDisplayValue | null
	mine: PlanDisplayValue | null
	outcome: PlanOutcome
	record_id: string | null
	dependency: boolean
}

export interface ConflictHunk {
	base_lines: string[]
	theirs_lines: string[]
	mine_lines: string[]
}

export interface PlanConflict {
	id: string
	area: RecordArea
	target_key: string
	path: string
	key_path: string | null
	label: string
	base: PlanDisplayValue
	theirs: PlanDisplayValue
	mine: PlanDisplayValue
	default: ModpackChoice
	hunk: ConflictHunk | null
}

export interface PlanNotApplicable {
	record_id: string | null
	target_key: string
	kind: RecordKind
	label: string
	path: string
	key_path: string | null
	reason: NotApplicableReason
	before: PlanDisplayValue | null
	after: PlanDisplayValue | null
}

export interface VersionChange {
	from: string | null
	to: string | null
}

export interface PlatformChange {
	game_version: VersionChange | null
	loader: VersionChange | null
	loader_version: VersionChange | null
}

export type PreviewWarning =
	| { code: 'unchecked_added'; count: number }
	| { code: 'manual_downloads'; count: number }
	| { code: 'server_online' }
	| { code: 'baseline_rebuilt' }

export interface PlanCounts {
	content: number
	files: number
	config_keys: number
	conflicts: number
	not_applicable: number
}

export interface ModpackUpdatePreview {
	owner: ModpackOwner
	history_id: string
	from: ModpackVersionInfo
	to: ModpackVersionInfo
	platform_change: PlatformChange
	applied: PlanItem[]
	kept: PlanItem[]
	conflicts: PlanConflict[]
	not_applicable: PlanNotApplicable[]
	counts: PlanCounts
	touched_paths: string[]
	touched_paths_more: number
	warnings: PreviewWarning[]
}

export interface ServerUpdateRequest {
	source: ModpackUpdateSource
	choices?: ModpackChoices
	install_server?: boolean
	trigger?: ModpackUpdateTrigger
}

export interface InstanceUpdateRequest {
	source: ModpackUpdateSource
	choices?: ModpackChoices
	trigger?: ModpackUpdateTrigger
}

export type ServerUpdateOutcome =
	| { outcome: 'updated'; report: SshModpackInstallReport }
	| { outcome: 'needs_review'; conflicts: number }
	| { outcome: 'not_automatic' }

export type InstanceUpdateOutcome =
	| { outcome: 'started'; job: InstallJobSnapshot }
	| { outcome: 'needs_review'; conflicts: number }
	| { outcome: 'not_automatic' }
	| { outcome: 'running' }

export type UndoAction =
	| 'content_removed'
	| 'content_restored'
	| 'content_enabled'
	| 'content_disabled'
	| 'content_side_restored'
	| 'file_removed'
	| 'file_restored'
	| 'config_key_restored'
	| 'config_key_removed'
	| 'config_key_added'
	| 'config_lines_restored'

export type UndoFailure =
	| 'record_not_found'
	| 'baseline_missing'
	| 'pack_unavailable'
	| 'nothing_to_undo'
	| 'content_not_reinstallable'
	| 'key_shares_lines_with_others'
	| 'file_text_unavailable'

export type UndoEffect =
	| { result: 'done'; action: UndoAction; label: string; path: string }
	| { result: 'failed'; reason: UndoFailure; label: string; path: string }

export interface UndoResult {
	effect: UndoEffect
	history: ModpackOwnerHistory
}
