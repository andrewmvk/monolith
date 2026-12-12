import { defineMessages, type MessageDescriptor } from '@modrinth/ui'

import type { RecordKind } from '@/platform/app-lib/modpack-history/types'

export type FormatMessage = (
	descriptor: MessageDescriptor,
	values?: Record<string, unknown>,
) => string

export const yourChangeMessages: Record<RecordKind, MessageDescriptor> = defineMessages({
	content_added: { id: 'modpack-history.change.content-added', defaultMessage: 'You added it' },
	content_removed: {
		id: 'modpack-history.change.content-removed',
		defaultMessage: 'You removed it',
	},
	content_disabled: {
		id: 'modpack-history.change.content-disabled',
		defaultMessage: 'You disabled it',
	},
	content_enabled: {
		id: 'modpack-history.change.content-enabled',
		defaultMessage: 'You enabled it',
	},
	content_side_changed: {
		id: 'modpack-history.change.content-side-changed',
		defaultMessage: 'You changed where it runs',
	},
	file_added: { id: 'modpack-history.change.file-added', defaultMessage: 'You added it' },
	file_removed: { id: 'modpack-history.change.file-removed', defaultMessage: 'You removed it' },
	file_edited: { id: 'modpack-history.change.file-edited', defaultMessage: 'You edited it' },
	config_key_changed: {
		id: 'modpack-history.change.config-key-changed',
		defaultMessage: 'You changed this setting',
	},
	config_lines_changed: {
		id: 'modpack-history.change.config-lines-changed',
		defaultMessage: 'You changed these lines',
	},
})

export const keptMessages = defineMessages({
	modAdded: { id: 'modpack-history.kept.mod-added', defaultMessage: 'You added this mod' },
	modRemoved: { id: 'modpack-history.kept.mod-removed', defaultMessage: 'You removed this mod' },
	fileAdded: { id: 'modpack-history.kept.file-added', defaultMessage: 'You added this file' },
	fileRemoved: { id: 'modpack-history.kept.file-removed', defaultMessage: 'You removed this file' },
	fileEdited: { id: 'modpack-history.kept.file-edited', defaultMessage: 'You edited this file' },
	disabled: { id: 'modpack-history.kept.disabled', defaultMessage: 'You disabled it' },
	enabled: { id: 'modpack-history.kept.enabled', defaultMessage: 'You enabled it' },
	side: {
		id: 'modpack-history.kept.side',
		defaultMessage: 'You changed it to run on {side}',
	},
	versionBoth: {
		id: 'modpack-history.kept.version-both',
		defaultMessage: 'You kept version {mine} (the modpack has {theirs})',
	},
	versionMine: {
		id: 'modpack-history.kept.version-mine',
		defaultMessage: 'You kept version {mine}',
	},
	versionChanged: {
		id: 'modpack-history.kept.version-changed',
		defaultMessage: 'You changed its version',
	},
	settingOne: {
		id: 'modpack-history.kept.setting-one',
		defaultMessage: 'You changed {name}: {before} → {after}',
	},
	settingOneHidden: {
		id: 'modpack-history.kept.setting-one-hidden',
		defaultMessage: 'You changed {name}',
	},
	settingFew: { id: 'modpack-history.kept.setting-few', defaultMessage: 'You changed {names}' },
	settingMany: {
		id: 'modpack-history.kept.setting-many',
		defaultMessage: 'You changed {count} settings',
	},
	packStillHasIt: {
		id: 'modpack-history.kept.pack-still-has-it',
		defaultMessage: 'The modpack still includes it',
	},
	packUpdatesIt: {
		id: 'modpack-history.kept.pack-updates-it',
		defaultMessage: 'The modpack also updates it to {version}',
	},
})

export const valueMessages = defineMessages({
	change: { id: 'modpack-history.value.change', defaultMessage: '{before} → {after}' },
	notSet: { id: 'modpack-history.value.not-set', defaultMessage: 'not set' },
	hidden: { id: 'modpack-history.value.hidden', defaultMessage: 'changed' },
	sideChange: {
		id: 'modpack-history.value.side-change',
		defaultMessage: 'Runs on: {before} → {after}',
	},
	server: { id: 'modpack-history.value.side-server', defaultMessage: 'server' },
	client: { id: 'modpack-history.value.side-client', defaultMessage: 'players' },
	both: { id: 'modpack-history.value.side-both', defaultMessage: 'both' },
	compare: {
		id: 'modpack-history.value.compare',
		defaultMessage: "Was: {base} · Yours: {mine} · The modpack's: {theirs}",
	},
	fieldVersion: { id: 'modpack-history.value.field-version', defaultMessage: 'Version' },
	fieldSide: { id: 'modpack-history.value.field-side', defaultMessage: 'Enabled for' },
	conflictHidden: {
		id: 'modpack-history.value.conflict-hidden',
		defaultMessage: 'The values are hidden',
	},
	inapplicable: {
		id: 'modpack-history.value.inapplicable',
		defaultMessage: '{change} · The modpack removed it',
	},
})
