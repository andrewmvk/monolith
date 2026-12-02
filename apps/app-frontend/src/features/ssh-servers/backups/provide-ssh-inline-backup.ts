import { defineMessages, provideAppBackup, useVIntl } from '@modrinth/ui'
import { type MaybeRefOrGetter, toValue } from 'vue'

import { listSshBackups } from '@/platform/app-lib/ssh-backups/commands'

import { useSshBackups } from './use-ssh-backups'

const messages = defineMessages({
	name: { id: 'app.ssh-servers.backups.inline-name', defaultMessage: 'Backup #{number}' },
	failed: {
		id: 'app.ssh-servers.backups.inline-failed',
		defaultMessage: 'The backup could not be created',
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
			const existing = await listSshBackups(toValue(serverId))
			const report = await createBackup(
				formatMessage(messages.name, { number: existing.length + 1 }),
				{ scope: 'server' },
				{ quiet: true },
			)
			if (!report) throw new Error(formatMessage(messages.failed))
		},
	})
}
