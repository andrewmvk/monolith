import { formatLoaderLabel, type MessageDescriptor } from '@modrinth/ui'

import type {
	ModpackRecord,
	ModpackUpdatePreview,
	PlanConflict,
	PlanDisplayValue,
	PlanItem,
	PlanNotApplicable,
	PlanYourChange,
	PlatformChange,
	RecordArea,
	RecordKind,
	RecordValue,
	VersionChange,
} from '@/platform/app-lib/modpack-history/types'
import {
	blankRow,
	type ChangeGroup,
	type ChangeKind,
	type ChangeRow,
	compareRows,
	type GroupId,
} from '@/shared/components/change-groups/change-groups'
import { splitConfigPath } from '@/shared/components/change-groups/change-summary'

import {
	type FormatMessage,
	keptMessages,
	valueMessages,
	yourChangeMessages,
} from './change-messages'
import { type VersionDirection, versionDirection } from './version-direction'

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

function versionOf(value: PlanDisplayValue | null | undefined): string | null {
	return value?.text || null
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

function subjectOf(record: ModpackRecord) {
	return record.area === 'content' ? record.target_key : `path:${record.path}`
}

/** The label of a change of a config file, without the file name its row already shows. */
function settingName(record: ModpackRecord) {
	const prefix = `${splitConfigPath(record.path).name} `
	if (!record.label.startsWith(prefix)) return record.label
	const rest = record.label.slice(prefix.length)
	return rest.charAt(0).toUpperCase() + rest.slice(1)
}

/** One change among others of the same file. It has no name when its kind says it all. */
function childRow(record: ModpackRecord, format: FormatMessage): ChangeRow {
	return {
		...journalRow(record, format),
		name: record.area === 'config' ? settingName(record) : '',
		folder: '',
		shortFolder: '',
		fullPath: null,
	}
}

function subjectRow(records: ModpackRecord[], format: FormatMessage): ChangeRow {
	const [first] = records
	const rows = records.map((record) => journalRow(record, format))
	const [only] = rows
	const fileName = splitConfigPath(first.path).name
	const place = first.area === 'content' ? {} : placeOf('file', first.path, fileName)
	if (records.length === 1) {
		const keyed = first.area === 'config' && first.label !== fileName
		const detail = keyed
			? [settingName(first), only.detail].filter((part) => part !== null).join(': ')
			: only.detail
		return { ...only, ...place, detail }
	}
	const sameChange = rows.every((row) => row.change === only.change)
	return {
		...only,
		...place,
		id: subjectOf(first),
		change: sameChange ? only.change : 'yours',
		version: rows.find((row) => row.version !== null)?.version ?? null,
		disabled: rows.some((row) => row.disabled),
		detail: null,
		children: records.map((record) => childRow(record, format)),
	}
}

export function buildJournalGroups(records: ModpackRecord[], format: FormatMessage): ChangeGroup[] {
	const subjects = new Map<string, ModpackRecord[]>()
	for (const record of records) {
		const key = subjectOf(record)
		const found = subjects.get(key)
		if (found) found.push(record)
		else subjects.set(key, [record])
	}
	return contentAndConfigGroups(
		Array.from(subjects.values(), (changes) => subjectRow(changes, format)),
	)
}

function updateKind(item: PlanItem, packDirection: VersionDirection): ChangeKind {
	if (item.area !== 'content') return 'updated'
	const direction = versionDirection(versionOf(item.base), versionOf(item.theirs))
	if (direction === 'up') return 'upgraded'
	if (direction === 'down') return 'downgraded'
	if (direction === 'same') return 'updated'
	return packDirection === 'down' ? 'downgraded' : 'upgraded'
}

function isYourChange(item: PlanItem): boolean {
	if (item.outcome === 'your_change_reapplied') return item.your_changes.length > 0
	return item.outcome === 'your_change_kept' || item.outcome === 'your_removal_kept'
}

function yourChangeKind(item: PlanItem): ChangeKind {
	const flag =
		item.your_changes.find((change) => change.field === 'enabled') ?? item.your_changes[0]
	if (flag?.field === 'enabled') return flag.mine.text === 'disabled' ? 'disabled' : 'enabled'
	if (flag) return 'yours'
	switch (item.kind) {
		case 'content_removed':
		case 'file_removed':
			return 'removed'
		case 'content_added':
		case 'file_added':
			return 'added'
		case 'file_edited':
			return 'yours'
		default:
			return 'kept'
	}
}

function itemKind(item: PlanItem, packDirection: VersionDirection): ChangeKind | null {
	switch (item.outcome) {
		case 'pack_added':
			return 'added'
		case 'pack_updated':
			return updateKind(item, packDirection)
		case 'pack_removed':
			return 'removed'
		case 'your_change_reapplied':
			return isYourChange(item) ? yourChangeKind(item) : updateKind(item, packDirection)
		case 'your_change_kept':
		case 'your_removal_kept':
			return yourChangeKind(item)
		case 'superseded':
			return null
	}
}

function itemVersion(item: PlanItem, change: ChangeKind): string | null {
	if (item.area !== 'content') return null
	if (item.outcome === 'your_change_reapplied') {
		const kept = item.your_changes.some((entry) => entry.field === 'version')
		return kept ? versionOf(item.mine) : versionChange(versionOf(item.base), versionOf(item.theirs))
	}
	if (change === 'updated' || change === 'upgraded' || change === 'downgraded') {
		return versionChange(versionOf(item.base), versionOf(item.theirs))
	}
	if (change === 'added') return versionOf(item.theirs) ?? versionOf(item.mine)
	if (change === 'removed') return versionOf(item.base) ?? versionOf(item.mine)
	return versionOf(item.mine) ?? versionOf(item.theirs)
}

function itemDetail(item: PlanItem, change: ChangeKind, format: FormatMessage): string | null {
	if (item.area === 'content') return null
	if (change === 'added') return describeChange(null, item.theirs, format)
	if (change === 'removed') return describeChange(item.base, null, format)
	return describeChange(item.base, item.theirs, format)
}

function settingsText(changes: PlanYourChange[], format: FormatMessage): string | null {
	const settings = changes.filter((change) => change.field === 'setting')
	if (settings.length === 0) return null
	const [only] = settings
	if (settings.length === 1) {
		const name = only.name ?? ''
		if (only.base.masked || only.mine.masked) {
			return format(keptMessages.settingOneHidden, { name })
		}
		const notSet = format(valueMessages.notSet)
		return format(keptMessages.settingOne, {
			name,
			before: only.base.text != null ? oneLine(only.base.text) : notSet,
			after: only.mine.text != null ? oneLine(only.mine.text) : notSet,
		})
	}
	if (settings.length <= 3) {
		return format(keptMessages.settingFew, {
			names: settings.map((change) => change.name).join(', '),
		})
	}
	return format(keptMessages.settingMany, { count: settings.length })
}

function flagText(change: PlanYourChange, format: FormatMessage): string | null {
	if (change.field === 'enabled') {
		return format(change.mine.text === 'disabled' ? keptMessages.disabled : keptMessages.enabled)
	}
	if (change.field === 'side') {
		return format(keptMessages.side, { side: sideText(change.mine, format) })
	}
	if (change.field === 'version') {
		const mine = versionOf(change.mine)
		const theirs = versionOf(change.theirs)
		if (mine && theirs) return format(keptMessages.versionBoth, { mine, theirs })
		return mine ? format(keptMessages.versionMine, { mine }) : format(keptMessages.versionChanged)
	}
	return null
}

const KEPT_KIND_MESSAGES: Partial<Record<RecordKind, MessageDescriptor>> = {
	content_added: keptMessages.modAdded,
	content_removed: keptMessages.modRemoved,
	file_added: keptMessages.fileAdded,
	file_removed: keptMessages.fileRemoved,
	file_edited: keptMessages.fileEdited,
}

function packNote(item: PlanItem, format: FormatMessage): string | null {
	if (item.kind === 'content_removed' || item.kind === 'file_removed') {
		return format(keptMessages.packStillHasIt)
	}
	const theirs = versionOf(item.theirs)
	if (item.outcome === 'your_change_reapplied' && theirs && theirs !== versionOf(item.base)) {
		const kept = item.your_changes.some((change) => change.field === 'version')
		return kept ? null : format(keptMessages.packUpdatesIt, { version: theirs })
	}
	return null
}

/** What the user changed, in words, and what the modpack does with the same item. */
function yourChangeDetail(item: PlanItem, format: FormatMessage): string | null {
	const changes = item.your_changes.filter((change) => change.field !== 'setting')
	const parts = [
		...changes.map((change) => flagText(change, format)),
		settingsText(item.your_changes, format),
	].filter((part): part is string => part !== null)
	const kindMessage = KEPT_KIND_MESSAGES[item.kind as RecordKind]
	if (parts.length === 0 && kindMessage) parts.push(format(kindMessage))
	const note = packNote(item, format)
	if (note) parts.push(note)
	return parts.length > 0 ? parts.join(' · ') : null
}

function itemRow(
	item: PlanItem,
	packDirection: VersionDirection,
	format: FormatMessage,
): ChangeRow | null {
	const change = itemKind(item, packDirection)
	if (!change) return null
	const yours = isYourChange(item)
	return {
		...blankRow,
		...placeOf(item.area, item.path, item.label),
		id: `item:${item.id}`,
		item: rowItem(item.area),
		change,
		version: itemVersion(item, change),
		dependency: item.dependency,
		detail: yours ? yourChangeDetail(item, format) : itemDetail(item, change, format),
		choosable: item.choice_id !== null,
		configPath: item.choice_id,
		choiceName: item.choice_id !== null ? item.label : undefined,
	}
}

function conflictValue(
	conflict: PlanConflict,
	value: PlanDisplayValue,
	format: FormatMessage,
): string {
	if (conflict.key_path === 'side') return sideText(value, format)
	return value.text == null ? format(valueMessages.notSet) : oneLine(value.text)
}

function conflictDetail(conflict: PlanConflict, format: FormatMessage): string {
	if (conflict.mine.masked || conflict.theirs.masked) {
		return format(valueMessages.conflictHidden)
	}
	return format(valueMessages.compare, {
		base: conflictValue(conflict, conflict.base, format),
		mine: conflictValue(conflict, conflict.mine, format),
		theirs: conflictValue(conflict, conflict.theirs, format),
	})
}

const CONTENT_FIELDS: Record<string, MessageDescriptor> = {
	version: valueMessages.fieldVersion,
	side: valueMessages.fieldSide,
}

function conflictRow(conflict: PlanConflict, format: FormatMessage): ChangeRow {
	const field = conflict.area === 'content' ? CONTENT_FIELDS[conflict.key_path ?? ''] : undefined
	return {
		...blankRow,
		...placeOf(conflict.area, conflict.path, conflict.label),
		id: `conflict:${conflict.id}`,
		item: rowItem(conflict.area),
		change: 'conflict',
		conflict: true,
		configPath: conflict.id,
		choiceName: field ? `${conflict.label} (${format(field)})` : conflict.label,
		field: field ? format(field) : null,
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

function directionKind(change: VersionChange | null, packDirection: VersionDirection): ChangeKind {
	const direction = versionDirection(change?.from, change?.to)
	if (direction === 'up') return 'upgraded'
	if (direction === 'down') return 'downgraded'
	return packDirection === 'down' ? 'downgraded' : packDirection === 'up' ? 'upgraded' : 'updated'
}

function platformRows(change: PlatformChange, packDirection: VersionDirection): ChangeRow[] {
	const rows: ChangeRow[] = []
	const game = versionTexts(change.game_version)
	if (game) {
		rows.push({
			...blankRow,
			id: 'game',
			item: 'game',
			change: directionKind(change.game_version, packDirection),
			version: game,
		})
	}
	const loader = change.loader
		? versionTexts(change.loader, formatLoaderLabel)
		: versionTexts(change.loader_version)
	if (loader) {
		rows.push({
			...blankRow,
			id: 'loader',
			item: 'loader',
			change: change.loader ? 'updated' : directionKind(change.loader_version, packDirection),
			version: loader,
		})
	}
	return rows
}

export function buildPreviewGroups(
	preview: ModpackUpdatePreview,
	format: FormatMessage,
): ChangeGroup[] {
	const packDirection = versionDirection(preview.from.label, preview.to.label)
	const itemRows = [...preview.applied, ...preview.kept]
		.map((item) => itemRow(item, packDirection, format))
		.filter((row): row is ChangeRow => row !== null)
	const conflictRows = preview.conflicts.map((conflict) => conflictRow(conflict, format))
	const game = platformRows(preview.platform_change, packDirection)
	const inapplicable = preview.not_applicable.map((entry, index) =>
		notApplicableRow(entry, index, format),
	)
	return [
		...(game.length > 0 ? [{ id: 'game' as const, rows: game, choices: 0 }] : []),
		...contentAndConfigGroups([...conflictRows, ...itemRows]),
		...(inapplicable.length > 0 ? [groupOf(inapplicable, 'inapplicable')] : []),
	]
}
