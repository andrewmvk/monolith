import { defineMessages, type MessageDescriptor } from '@modrinth/ui'

import type { UndoAction, UndoFailure } from '@/platform/app-lib/modpack-history/types'

export const undoDoneMessages: Record<UndoAction, MessageDescriptor> = defineMessages({
	content_removed: {
		id: 'modpack-history.undo.done.content-removed',
		defaultMessage: '{label} was removed.',
	},
	content_restored: {
		id: 'modpack-history.undo.done.content-restored',
		defaultMessage: '{label} was put back.',
	},
	content_enabled: {
		id: 'modpack-history.undo.done.content-enabled',
		defaultMessage: '{label} is enabled again.',
	},
	content_disabled: {
		id: 'modpack-history.undo.done.content-disabled',
		defaultMessage: '{label} is disabled again.',
	},
	content_side_restored: {
		id: 'modpack-history.undo.done.content-side-restored',
		defaultMessage: '{label} runs where the modpack put it.',
	},
	file_removed: {
		id: 'modpack-history.undo.done.file-removed',
		defaultMessage: '{label} was removed.',
	},
	file_restored: {
		id: 'modpack-history.undo.done.file-restored',
		defaultMessage: '{label} is back as the modpack has it.',
	},
	config_key_restored: {
		id: 'modpack-history.undo.done.config-key-restored',
		defaultMessage: '{label} is back to the value of the modpack.',
	},
	config_key_removed: {
		id: 'modpack-history.undo.done.config-key-removed',
		defaultMessage: '{label} was removed from the file.',
	},
	config_key_added: {
		id: 'modpack-history.undo.done.config-key-added',
		defaultMessage: '{label} was put back in the file.',
	},
	config_lines_restored: {
		id: 'modpack-history.undo.done.config-lines-restored',
		defaultMessage: 'The lines of {label} are back as the modpack has them.',
	},
})

export const undoFailedMessages: Record<UndoFailure, MessageDescriptor> = defineMessages({
	record_not_found: {
		id: 'modpack-history.undo.failed.record-not-found',
		defaultMessage: 'This change is no longer listed. Refresh the list.',
	},
	baseline_missing: {
		id: 'modpack-history.undo.failed.baseline-missing',
		defaultMessage:
			'The original modpack is not available right now. Try again after the next install, update or swap.',
	},
	pack_unavailable: {
		id: 'modpack-history.undo.failed.pack-unavailable',
		defaultMessage: 'The modpack could not be downloaded again, so {label} was not changed.',
	},
	nothing_to_undo: {
		id: 'modpack-history.undo.failed.nothing-to-undo',
		defaultMessage: '{label} already matches the modpack.',
	},
	content_not_reinstallable: {
		id: 'modpack-history.undo.failed.content-not-reinstallable',
		defaultMessage: '{label} cannot be put back, because it is not on Modrinth.',
	},
	key_shares_lines_with_others: {
		id: 'modpack-history.undo.failed.key-shares-lines',
		defaultMessage: '{label} shares its lines with other changes, so it cannot be undone alone.',
	},
	file_text_unavailable: {
		id: 'modpack-history.undo.failed.file-text-unavailable',
		defaultMessage: 'The original text of {label} is not kept, so it was not changed.',
	},
	file_not_in_pack: {
		id: 'modpack-history.undo.failed.file-not-in-pack',
		defaultMessage: 'The modpack does not have a copy of {label}, so it was not changed.',
	},
})

export const undoMessages = defineMessages({
	doneTitle: { id: 'modpack-history.undo.done-title', defaultMessage: 'Change undone' },
	failedTitle: { id: 'modpack-history.undo.failed-title', defaultMessage: 'Nothing was undone' },
	errorTitle: {
		id: 'modpack-history.undo.error-title',
		defaultMessage: 'Could not undo the change',
	},
	running: { id: 'modpack-history.undo.running', defaultMessage: 'Undoing a change in {name}' },
	button: { id: 'modpack-history.undo.button', defaultMessage: 'Undo' },
	inactive: {
		id: 'modpack-history.undo.inactive',
		defaultMessage: 'Link the same modpack again to undo this.',
	},
	baselineMissing: {
		id: 'modpack-history.undo.baseline-missing',
		defaultMessage: 'The original modpack is not available right now.',
	},
	instanceRunning: {
		id: 'modpack-history.undo.instance-running',
		defaultMessage: 'Stop the game to undo a change.',
	},
	confirmTitle: {
		id: 'modpack-history.undo.confirm-title',
		defaultMessage: 'Remove what you added?',
	},
	confirmDescription: {
		id: 'modpack-history.undo.confirm-description',
		defaultMessage:
			'{label} is something you added, so undoing it deletes it from {name}. This cannot be undone.',
	},
	confirmProceed: { id: 'modpack-history.undo.confirm-proceed', defaultMessage: 'Remove it' },
})
