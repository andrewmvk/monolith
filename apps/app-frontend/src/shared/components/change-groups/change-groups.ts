import type { ConfigConflictReason } from '@/platform/app-lib/server-invites/types'

type ItemKind = 'mod' | 'config' | 'game' | 'loader'

/** The version of a change that a person picks: their own or the other side's. */
export type ChangeChoice = 'mine' | 'theirs'

export type ChangeKind =
	| 'added'
	| 'updated'
	| 'upgraded'
	| 'downgraded'
	| 'conflict'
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
	/** The row is not a conflict, but its change can be swapped for the other side's value. */
	choosable?: boolean
	reason: ConfigConflictReason | null
	configPath: string | null
	choiceName?: string
	detail?: string | null
	/** What a change to the same item is about, when an item has more than one change to choose. */
	field?: string | null
	/** The changes of a row that stands for more than one. */
	children?: ChangeRow[]
}

export interface ChangeGroup {
	id: GroupId
	rows: ChangeRow[]
	choices: number
}

const CHANGE_ORDER: Record<ChangeKind, number> = {
	conflict: 0,
	yours: 1,
	added: 2,
	upgraded: 3,
	downgraded: 4,
	updated: 5,
	enabled: 6,
	disabled: 7,
	removed: 8,
	kept: 9,
	inapplicable: 10,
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

export function compareRows(a: ChangeRow, b: ChangeRow) {
	return (
		Number(b.external) - Number(a.external) ||
		CHANGE_ORDER[a.change] - CHANGE_ORDER[b.change] ||
		(a.fullPath ?? a.name).localeCompare(b.fullPath ?? b.name)
	)
}
