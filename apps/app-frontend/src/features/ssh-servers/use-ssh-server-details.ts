import { defineMessages, type SelfHostedCapabilities, useVIntl } from '@modrinth/ui'

import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

const messages = defineMessages({
	capabilities: {
		id: 'app.ssh-servers.details.capabilities',
		defaultMessage:
			'SFTP: {sftp, select, true {available} other {unavailable}}. Commands: {commands, select, true {available} other {unavailable}}.',
	},
})

export function sshServerPath(id: string) {
	return `/hosting/manage/ssh/${encodeURIComponent(id)}`
}

/** Text that describes a saved SSH server, for tooltips next to its name. */
export function useSshServerDetails() {
	const { formatMessage } = useVIntl()

	/** What the last connection test found the server can do, or null if it was never tested. */
	function describeCapabilities(server: SshServer): SelfHostedCapabilities | null {
		if (!server.capabilities) return null
		const { sftp, exec } = server.capabilities
		return {
			sftp,
			commands: exec,
			description: formatMessage(messages.capabilities, {
				sftp: String(sftp),
				commands: String(exec),
			}),
		}
	}

	return { describeCapabilities }
}
