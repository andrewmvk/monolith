import type { ServerPropertiesSource } from '@modrinth/ui'
import { defineMessages, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { computed } from 'vue'

import { getSshProperties, patchSshProperties } from '@/platform/app-lib/ssh-properties/commands'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import { sshConsoleKeys } from '../console/queries'
import { useSshPower } from '../console/use-ssh-power'
import { useSshServerState } from '../console/use-ssh-server-state'
import { describeSshError } from '../error-messages'
import { useSshCapabilities } from '../use-ssh-capabilities'
import { sshServerPath } from '../use-ssh-server-details'
import { sshPropertiesKeys } from './queries'

const messages = defineMessages({
	savedText: {
		id: 'app.ssh-servers.settings.properties.saved-text',
		defaultMessage:
			"Changes apply after the server restarts. Monolith cannot restart this server, so restart it from your host's panel.",
	},
	savedTextRestartable: {
		id: 'app.ssh-servers.settings.properties.saved-text-restartable',
		defaultMessage: 'Changes apply after the server restarts.',
	},
})

/**
 * Lets the shared properties page edit the `server.properties` of a saved server over SFTP. The
 * page keeps its own fields and save bar; this only says where the properties live.
 */
export function useSshPropertiesSource(server: () => SshServer): ServerPropertiesSource {
	const { formatMessage } = useVIntl()
	const queryClient = useQueryClient()
	const { commandsAvailable } = useSshCapabilities(server)
	const { run } = useSshPower()
	const { phase } = useSshServerState()
	const serverRunning = computed(() => phase.value === 'online' || phase.value === 'starting')

	return {
		get serverId() {
			return server().id
		},
		queryKey: computed(() => sshPropertiesKeys.all(server().id)),
		enabled: computed(() => true),
		load: () => getSshProperties(server().id),
		save: async (patch) => {
			const id = server().id
			try {
				await patchSshProperties(id, patch)
			} catch (error) {
				throw new Error(describeSshError(error, formatMessage))
			}
			void queryClient.invalidateQueries({ queryKey: sshConsoleKeys.capabilities(id) })
		},
		canEdit: computed(() => true),
		editDeniedMessage: computed(() => undefined),
		canRestart: computed(() => commandsAvailable.value && serverRunning.value),
		restart: async () => {
			await run('restart')
		},
		busy: computed(() => false),
		filesTabLink: computed(() => `${sshServerPath(server().id)}/files`),
		checksMotd: false,
		missingPropertiesBelow: true,
		showAllProperties: true,
		get saveSuccessText() {
			return formatMessage(
				commandsAvailable.value ? messages.savedTextRestartable : messages.savedText,
			)
		},
	}
}
