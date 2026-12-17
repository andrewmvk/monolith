import { defineMessages } from '@modrinth/ui'

/** Texts shared by the screens that put a modpack on a server. */
export const packMessages = defineMessages({
	readFailed: {
		id: 'app.ssh-servers.pack.read-failed',
		defaultMessage: 'This modpack could not be read',
	},
	madeFor: {
		id: 'app.ssh-servers.pack.made-for',
		defaultMessage: 'Made for {platform}',
	},
	replaceDescription: {
		id: 'app.ssh-servers.pack.replace-description',
		defaultMessage:
			'Everything on {server} is deleted: the world, logs, crash reports, and the old mods, configs and server jar. Only the settings, the EULA, operators, whitelist and bans stay. A backup is made first.',
	},
})
