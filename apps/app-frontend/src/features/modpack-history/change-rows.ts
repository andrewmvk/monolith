import { formatLoaderLabel } from '@modrinth/ui'

import {
	blankRow,
	type ChangeGroup,
	type ChangeKind,
	type ChangeRow,
	compareRows,
	type GroupId,
} from '@/features/server-invites/change-groups'
import { splitConfigPath } from '@/features/server-invites/change-summary'
import type {
	ModpackRecord,
	ModpackUpdatePreview,
	PlanConflict,
	PlanDisplayValue,
	PlanItem,
	PlanNotApplicable,
	PlatformChange,
	RecordArea,
	RecordKind,
	RecordValue,
	VersionChange,
} from '@/platform/app-lib/modpack-history/types'

import { type FormatMessage, valueMessages, yourChangeMessages } from './change-messages'

type RowItem = ChangeRow['item']

const SIDE_MESSAGES = {
	server: valueMessages.server,
	client: valueMessages.client,
	both: valueMessages.both,
}

const JOURNAL_SYMBOLS: Record<RecordKind, ChangeKind> = {
	content_added: 'added',
	content_removed: 'removed',
	content_disabled: 'disabled',
	content_enabled: 'enabled',
	content_side_changed: 'yours',
	file_added: 'added',
	file_removed: 'removed',
	file_edited: 'yours',
	config_key_changed: 'yours',
	config_lines_changed: 'yours',
}

const ID_LIKE_VERSION = /^(?:(?=.*[0-9A-Z])[A-Za-z0-9]{8}|[0-9a-f]{16,}|cf:[0-9]+)$/

function rowItem(area: RecordArea): RowItem {
	return area === 'content' ? 'mod' : 'config'
}

function areaOfKind(kind: RecordKind): RecordArea {
	if (kind.startsWith('content_')) return 'content'
	return kind.startsWith('file_') ? 'file' : 'config'
}

function placeOf(area: RecordArea, path: string, label: string) {
	if (area === 'content') return { name: label, folder: '', shortFolder: '', fullPath: null }
	const split = splitConfigPath(path)
	if (label === split.name) {
		return { name: label, folder: split.folder, shortFolder: split.shortFolder, fullPath: path }
	}
	return {
		name: label,
		folder: path,
		shortFolder: split.shortFolder ? `${split.shortFolder}/${split.name}` : split.name,
		fullPath: path,
	}
}

function displayOf(value: RecordValue | null): PlanDisplayValue | null {
	if (value === null) return null
	if ('text' in value) {
		return { text: value.text.text, masked: false, truncated: value.text.truncated }
	}
	return { text: null, masked: true, truncated: false }
}

function oneLine(text: string): string {
	return text.replace(/\s+/g, ' ').trim()
}

function readableVersion(text: string | null | undefined): string | null {
	if (!text) return null
	return ID_LIKE_VERSION.test(text.trim()) ? null : text
}

function versionOf(value: PlanDisplayValue | null | undefined): string | null {
	return readableVersion(value?.text)
}

function versionChange(from: string | null, to: string | null): string | null {
	if (from && to && from !== to) return `${from} → ${to}`
	return to ?? from
}

function describeChange(
	before: PlanDisplayValue | null,
	after: PlanDisplayValue | null,
	format: FormatMessage,
): string | null {
	if (!before && !after) return null
	if (before?.masked || after?.masked) return format(valueMessages.hidden)
	const notSet = format(valueMessages.notSet)
	return format(valueMessages.change, {
		before: before?.text != null ? oneLine(before.text) : notSet,
		after: after?.text != null ? oneLine(after.text) : notSet,
	})
}

function sideText(value: PlanDisplayValue | null, format: FormatMessage): string {
	const text = value?.text
	if (text === 'server' || text === 'client' || text === 'both') {
		return format(SIDE_MESSAGES[text])
	}
	return text ?? format(valueMessages.notSet)
}

function groupOf(rows: ChangeRow[], id: GroupId): ChangeGroup {
	return {
		id,
		rows: [...rows].sort(compareRows),
		choices: rows.filter((row) => row.conflict).length,
	}
}

function contentAndConfigGroups(rows: ChangeRow[]): ChangeGroup[] {
	const mods = rows.filter((row) => row.item === 'mod')
	const configs = rows.filter((row) => row.item === 'config')
	return [
		...(mods.length > 0 ? [groupOf(mods, 'mods')] : []),
		...(configs.length > 0 ? [groupOf(configs, 'configs')] : []),
	]
}

function journalKind(record: ModpackRecord): ChangeKind {
	if (record.kind === 'config_key_changed' && record.change === 'added') return 'added'
	if (record.kind === 'config_key_changed' && record.change === 'removed') return 'removed'
	return JOURNAL_SYMBOLS[record.kind]
}

function journalDetail(record: ModpackRecord, format: FormatMessage): string | null {
	const before = displayOf(record.before)
	const after = displayOf(record.after)
	if (record.kind === 'content_side_changed') {
		return format(valueMessages.sideChange, {
			before: sideText(before, format),
			after: sideText(after, format),
		})
	}
	return record.area === 'content' ? null : describeChange(before, after, format)
}

function journalVersion(record: ModpackRecord): string | null {
	if (record.kind === 'content_added') return versionOf(displayOf(record.after))
	if (record.kind === 'content_removed') return versionOf(displayOf(record.before))
	return null
}

function journalRow(record: ModpackRecord, format: FormatMessage): ChangeRow {
	return {
		...blankRow,
		...placeOf(record.area, record.path, record.label),
		id: record.id,
		item: rowItem(record.area),
		change: journalKind(record),
		version: journalVersion(record),
		dependency: record.detail.dependency,
		disabled: record.detail.disabled,
		detail: journalDetail(record, format),
	}
}

export function buildJournalGroups(records: ModpackRecord[], format: FormatMessage): ChangeGroup[] {
	return contentAndConfigGroups(records.map((record) => journalRow(record, format)))
}

function itemKind(item: PlanItem): ChangeKind | null {
	switch (item.outcome) {
		case 'pack_added':
			return 'added'
		case 'pack_updated':
			return 'updated'
		case 'pack_removed':
			return 'removed'
		case 'your_change_reapplied':
		case 'your_change_kept':
		case 'your_removal_kept':
			return 'kept'
		case 'superseded':
			return null
	}
}

function itemVersion(item: PlanItem, change: ChangeKind): string | null {
	if (item.area !== 'content') return null
	if (change === 'updated') return versionChange(versionOf(item.base), versionOf(item.theirs))
	if (change === 'added') return versionOf(item.theirs) ?? versionOf(item.mine)
	if (change === 'removed') return versionOf(item.base) ?? versionOf(item.mine)
	return versionOf(item.mine) ?? versionOf(item.theirs)
}

function itemDetail(item: PlanItem, change: ChangeKind, format: FormatMessage): string | null {
	if (item.area === 'content' || change === 'kept') return null
	if (change === 'added') return describeChange(null, item.theirs, format)
	if (change === 'removed') return describeChange(item.base, null, format)
	return describeChange(item.base, item.theirs, format)
}

function itemRow(item: PlanItem, format: FormatMessage): ChangeRow | null {
	const change = itemKind(item)
	if (!change) return null
	return {
		...blankRow,
		...placeOf(item.area, item.path, item.label),
		id: `item:${item.id}`,
		item: rowItem(item.area),
		change,
		version: itemVersion(item, change),
		dependency: item.dependency,
		detail: itemDetail(item, change, format),
	}
}

function conflictDetail(conflict: PlanConflict, format: FormatMessage): string {
	if (conflict.mine.masked || conflict.theirs.masked) {
		return format(valueMessages.conflictHidden)
	}
	const unset = format(valueMessages.notSet)
	const show = (value: PlanDisplayValue) => {
		if (value.text == null) return unset
		if (conflict.area !== 'content') return oneLine(value.text)
		return readableVersion(value.text) ?? format(valueMessages.otherVersion)
	}
	return format(valueMessages.conflict, {
		mine: show(conflict.mine),
		theirs: show(conflict.theirs),
	})
}

function conflictRow(conflict: PlanConflict, format: FormatMessage): ChangeRow {
	return {
		...blankRow,
		...placeOf(conflict.area, conflict.path, conflict.label),
		id: `conflict:${conflict.id}`,
		item: rowItem(conflict.area),
		change: 'yours',
		conflict: true,
		configPath: conflict.id,
		choiceName: conflict.label,
		detail: conflictDetail(conflict, format),
	}
}

function notApplicableRow(
	entry: PlanNotApplicable,
	index: number,
	format: FormatMessage,
): ChangeRow {
	const area = areaOfKind(entry.kind)
	return {
		...blankRow,
		...placeOf(area, entry.path, entry.label),
		id: `inapplicable:${entry.record_id ?? `${entry.target_key}:${index}`}`,
		item: rowItem(area),
		change: 'inapplicable',
		detail: format(valueMessages.inapplicable, { change: format(yourChangeMessages[entry.kind]) }),
	}
}

function versionTexts(change: VersionChange | null, transform?: (value: string) => string) {
	if (!change) return null
	const from = change.from && transform ? transform(change.from) : change.from
	const to = change.to && transform ? transform(change.to) : change.to
	return versionChange(from, to)
}

function platformRows(change: PlatformChange): ChangeRow[] {
	const rows: ChangeRow[] = []
	const game = versionTexts(change.game_version)
	if (game) {
		rows.push({ ...blankRow, id: 'game', item: 'game', change: 'updated', version: game })
	}
	const loader = change.loader
		? versionTexts(change.loader, formatLoaderLabel)
		: versionTexts(change.loader_version)
	if (loader) {
		rows.push({ ...blankRow, id: 'loader', item: 'loader', change: 'updated', version: loader })
	}
	return rows
}

export function buildPreviewGroups(
	preview: ModpackUpdatePreview,
	format: FormatMessage,
): ChangeGroup[] {
	const itemRows = [...preview.applied, ...preview.kept]
		.map((item) => itemRow(item, format))
		.filter((row): row is ChangeRow => row !== null)
	const conflictRows = preview.conflicts.map((conflict) => conflictRow(conflict, format))
	const game = platformRows(preview.platform_change)
	const inapplicable = preview.not_applicable.map((entry, index) =>
		notApplicableRow(entry, index, format),
	)
	return [
		...(game.length > 0 ? [{ id: 'game' as const, rows: game, choices: 0 }] : []),
		...contentAndConfigGroups([...conflictRows, ...itemRows]),
		...(inapplicable.length > 0 ? [groupOf(inapplicable, 'inapplicable')] : []),
	]
}
