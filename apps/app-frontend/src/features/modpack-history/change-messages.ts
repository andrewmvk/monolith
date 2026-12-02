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

export const valueMessages = defineMessages({
	change: { id: 'modpack-history.value.change', defaultMessage: '{before} → {after}' },
	notSet: { id: 'modpack-history.value.not-set', defaultMessage: 'not set' },
	otherVersion: { id: 'modpack-history.value.other-version', defaultMessage: 'another version' },
	hidden: { id: 'modpack-history.value.hidden', defaultMessage: 'changed' },
	sideChange: {
		id: 'modpack-history.value.side-change',
		defaultMessage: 'Runs on: {before} → {after}',
	},
	server: { id: 'modpack-history.value.side-server', defaultMessage: 'server' },
	client: { id: 'modpack-history.value.side-client', defaultMessage: 'players' },
	both: { id: 'modpack-history.value.side-both', defaultMessage: 'both' },
	conflict: {
		id: 'modpack-history.value.conflict',
		defaultMessage: "Yours: {mine} · The dev's: {theirs}",
	},
	conflictHidden: {
		id: 'modpack-history.value.conflict-hidden',
		defaultMessage: 'The values are hidden',
	},
	inapplicable: {
		id: 'modpack-history.value.inapplicable',
		defaultMessage: '{change} · The modpack removed it',
	},
})
