import type {
	ConfigChange,
	ConfigConflictReason,
	InviteDiff,
} from '@/platform/app-lib/server-invites/types'

import { splitConfigPath } from './change-summary'

type ItemKind = 'mod' | 'config' | 'game' | 'loader'

export type ChangeKind =
	| 'added'
	| 'updated'
	| 'removed'
	| 'yours'
	| 'kept'
	| 'disabled'
	| 'enabled'
	| 'inapplicable'

export type GroupId = 'game' | 'mods' | 'configs' | 'inapplicable'

export interface ChangeRow {
	id: string
	item: ItemKind
	change: ChangeKind
	name: string
	folder: string
	shortFolder: string
	fullPath: string | null
	version: string | null
	external: boolean
	dependency: boolean
	disabled: boolean
	conflict: boolean
	reason: ConfigConflictReason | null
	configPath: string | null
	choiceName?: string
	detail?: string | null
}

export interface ChangeGroup {
	id: GroupId
	rows: ChangeRow[]
	choices: number
}

const GROUP_ORDER: GroupId[] = ['game', 'mods', 'configs', 'inapplicable']

const CHANGE_ORDER: Record<ChangeKind, number> = {
	yours: 0,
	added: 1,
	updated: 2,
	enabled: 3,
	disabled: 4,
	removed: 5,
	kept: 6,
	inapplicable: 7,
}

export const blankRow = {
	name: '',
	folder: '',
	shortFolder: '',
	fullPath: null,
	version: null,
	external: false,
	dependency: false,
	disabled: false,
	conflict: false,
	reason: null,
	configPath: null,
} satisfies Omit<ChangeRow, 'id' | 'item' | 'change'>

function versionChange(current: string | null, next: string | null) {
	if (current && next) return `${current} → ${next}`
	return next ?? current
}

function diffRow(diff: InviteDiff, index: number): ChangeRow | undefined {
	const version = versionChange(diff.current_version_name, diff.new_version_name)
	switch (diff.kind) {
		case 'game_version_updated':
			return { ...blankRow, id: 'game', item: 'game', change: 'updated', version }
		case 'loader_updated':
			return { ...blankRow, id: 'loader', item: 'loader', change: 'updated', version }
		case 'added':
		case 'updated':
		case 'removed': {
			const name = diff.file_name ?? ''
			return {
				...blankRow,
				id: `mod:${diff.kind}:${name || index}`,
				item: 'mod',
				change: diff.kind,
				name,
				version:
					diff.kind === 'removed'
						? diff.current_version_name
						: (diff.new_version_name ?? diff.current_version_name),
				external: diff.external,
				dependency: diff.dependency,
			}
		}
		default:
			return undefined
	}
}

function configChangeKind(change: ConfigChange): ChangeKind {
	if (change.conflict) return 'yours'
	if (change.kind === 'removed') return change.kept ? 'kept' : 'removed'
	return change.kind === 'added' ? 'added' : 'updated'
}

function configRow(change: ConfigChange): ChangeRow {
	const { name, folder, shortFolder } = splitConfigPath(change.path)
	return {
		...blankRow,
		id: `config:${change.path}`,
		item: 'config',
		change: configChangeKind(change),
		name,
		folder,
		shortFolder,
		fullPath: `config/${change.path}`,
		conflict: change.conflict,
		reason: change.reason,
		configPath: change.path,
	}
}

export function compareRows(a: ChangeRow, b: ChangeRow) {
	return (
		Number(b.external) - Number(a.external) ||
		CHANGE_ORDER[a.change] - CHANGE_ORDER[b.change] ||
		(a.fullPath ?? a.name).localeCompare(b.fullPath ?? b.name)
	)
}

function groupIdOf(row: ChangeRow): GroupId {
	if (row.item === 'game' || row.item === 'loader') return 'game'
	return row.item === 'mod' ? 'mods' : 'configs'
}

export function buildChangeGroups(diffs: InviteDiff[], configs: ConfigChange[]): ChangeGroup[] {
	const rows = [
		...diffs.map(diffRow).filter((row): row is ChangeRow => row !== undefined),
		...configs.map(configRow),
	]
	return GROUP_ORDER.map((id) => {
		const inGroup = rows.filter((row) => groupIdOf(row) === id)
		return {
			id,
			rows: id === 'game' ? inGroup : inGroup.sort(compareRows),
			choices: inGroup.filter((row) => row.conflict).length,
		}
	}).filter((group) => group.rows.length > 0)
}
