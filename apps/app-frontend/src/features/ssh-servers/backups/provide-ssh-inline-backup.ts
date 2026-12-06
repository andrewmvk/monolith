import { defineMessages, provideAppBackup, useVIntl } from '@modrinth/ui'
import type { MaybeRefOrGetter } from 'vue'

import { useSshBackups } from './use-ssh-backups'

const messages = defineMessages({
	name: { id: 'app.ssh-servers.backups.inline-name', defaultMessage: 'Backup {date}' },
	notCreated: {
		id: 'app.ssh-servers.backups.inline-not-created',
		defaultMessage: 'The backup was not created',
	},
})

/**
 * Lets the content flows that recommend a backup before they change anything make one of the
 * whole server, the way they do for a Modrinth Hosting server. It waits for the backup to finish,
 * and fails when it was not made, which the flow shows next to its button.
 */
export function provideSshInlineBackup(serverId: MaybeRefOrGetter<string>) {
	const { formatMessage } = useVIntl()
	const { createBackup } = useSshBackups(serverId)

	provideAppBackup({
		isServer: true,
		async createBackup() {
			const report = await createBackup(
				formatMessage(messages.name, { date: new Date().toLocaleString() }),
				{ quiet: true },
			)
			if (!report) throw new Error(formatMessage(messages.notCreated))
		},
	})
}
