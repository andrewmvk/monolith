import { defineMessages } from '@modrinth/ui'

export const customizationsMessages = defineMessages({
	intro: {
		id: 'modpack-history.settings.intro',
		defaultMessage:
			'Your changes on top of {pack} {version}. They are kept when the modpack updates.',
	},
	reloading: {
		id: 'modpack-history.settings.reloading',
		defaultMessage: 'Checking for changes...',
	},
	baselineMissing: {
		id: 'modpack-history.settings.baseline-missing',
		defaultMessage:
			'The original modpack is not available right now, so your changes cannot be listed or undone. This comes back after the next install, update or swap of the modpack.',
	},
	automatic: {
		id: 'modpack-history.settings.automatic',
		defaultMessage: 'Update automatically',
	},
	automaticDescription: {
		id: 'modpack-history.settings.automatic-description',
		defaultMessage:
			'Installs new versions of the modpack while the game is not running, and keeps your changes. If a change of yours clashes with the update, nothing is installed and you are asked to review it.',
	},
	sendToPlayers: {
		id: 'modpack-history.settings.send-to-players',
		defaultMessage: 'Send to players',
	},
	sharingFailed: {
		id: 'modpack-history.settings.sharing-failed',
		defaultMessage: 'Could not change what players get',
	},
	emptyHeading: {
		id: 'modpack-history.settings.empty-heading',
		defaultMessage: 'No changes yet',
	},
	emptyDescription: {
		id: 'modpack-history.settings.empty-description',
		defaultMessage:
			'Mods you add, remove or disable, and files you edit, are listed here and kept when the modpack updates.',
	},
	loadFailedHeading: {
		id: 'modpack-history.settings.load-failed-heading',
		defaultMessage: 'Could not read your changes',
	},
	noPackHeading: {
		id: 'modpack-history.settings.no-pack-heading',
		defaultMessage: 'No modpack is linked',
	},
	noPackDescription: {
		id: 'modpack-history.settings.no-pack-description',
		defaultMessage: 'Your changes are recorded once a modpack is linked.',
	},
	refreshFailed: {
		id: 'modpack-history.settings.refresh-failed',
		defaultMessage: 'Could not refresh your changes',
	},
	modeFailed: {
		id: 'modpack-history.settings.mode-failed',
		defaultMessage: 'Could not change the update setting',
	},
})
