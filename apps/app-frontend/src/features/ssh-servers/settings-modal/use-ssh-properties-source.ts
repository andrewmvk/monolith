import type { ServerPropertiesSource } from '@modrinth/ui'
import { defineMessages, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { computed } from 'vue'

import { getSshProperties, patchSshProperties } from '@/platform/app-lib/ssh-properties/commands'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import { sshConsoleKeys } from '../console/queries'
import { describeSshError } from '../error-messages'
import { sshServerPath } from '../use-ssh-server-details'
import { sshPropertiesKeys } from './queries'

const messages = defineMessages({
	savedText: {
		id: 'app.ssh-servers.settings.properties.saved-text',
		defaultMessage:
			"Changes apply after the server restarts. Monolith cannot restart servers, so restart it from your host's panel.",
	},
})

/**
 * Lets the shared properties page edit the `server.properties` of a saved server over SFTP. The
 * page keeps its own fields and save bar; this only says where the properties live.
 */
export function useSshPropertiesSource(server: () => SshServer): ServerPropertiesSource {
	const { formatMessage } = useVIntl()
	const queryClient = useQueryClient()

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
		canRestart: computed(() => false),
		busy: computed(() => false),
		filesTabLink: computed(() => `${sshServerPath(server().id)}/files`),
		checksMotd: false,
		missingPropertiesBelow: true,
		showAllProperties: true,
		get saveSuccessText() {
			return formatMessage(messages.savedText)
		},
	}
}
