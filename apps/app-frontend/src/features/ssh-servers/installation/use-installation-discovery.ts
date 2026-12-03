import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { type Ref, ref, watch } from 'vue'

import { detectSshInstallation, setSshInstallation } from '@/platform/app-lib/ssh-install/commands'
import type {
	SshDetectedInstallation,
	SshInstallationChange,
} from '@/platform/app-lib/ssh-install/types'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import { describeSshError, isSshConnectionProblem } from '../error-messages'
import { invalidateSshServerInstallation } from '../queries'
import { platformLabel } from './use-ssh-install'

const messages = defineMessages({
	loadedTitle: {
		id: 'app.ssh-servers.discovery.loaded-title',
		defaultMessage: 'Loaded the server settings from its Monolith data',
	},
	loadedText: {
		id: 'app.ssh-servers.discovery.loaded-text',
		defaultMessage: '{server} runs {platform}.',
	},
	detectFailed: {
		id: 'app.ssh-servers.installation.detect-failed',
		defaultMessage: 'Could not look at the server',
	},
	detectNothing: {
		id: 'app.ssh-servers.installation.detect-nothing',
		defaultMessage: 'Nothing detected',
	},
	detectNothingText: {
		id: 'app.ssh-servers.installation.detect-nothing-text',
		defaultMessage:
			'The files on the server do not say which loader or Minecraft version it runs. Choose them with Edit.',
	},
})

/** The servers that were looked at already in this session, so each is looked at once. */
const discoveredServers = new Set<string>()

/** Whether every value found was recorded by Monolith on the server, with none guessed. */
export function isFromManifest(found: SshDetectedInstallation): boolean {
	return found.evidence.length > 0 && found.evidence.every((item) => item.source === 'manifest')
}

/** What to record for a server after a detection, keeping what the server already has for a field that was not found. */
export function detectedInstallationChange(
	server: SshServer,
	found: SshDetectedInstallation,
): SshInstallationChange {
	const loader = found.loader ?? server.loader
	const sameLoader = loader === server.loader
	return {
		loader,
		game_version: found.game_version ?? server.game_version,
		loader_version:
			found.loader_version ?? (found.loader && !sameLoader ? null : server.loader_version),
	}
}

/**
 * The change that fills the fields a server has not got yet from what was found, or null when
 * there is nothing to fill. A value the server already has is never replaced.
 */
export function fillEmptyInstallationFields(
	server: SshServer,
	found: SshDetectedInstallation,
): SshInstallationChange | null {
	const change: SshInstallationChange = {
		loader: server.loader ?? found.loader,
		game_version: server.game_version ?? found.game_version,
		loader_version: server.loader_version ?? found.loader_version,
	}
	const fills =
		change.loader !== server.loader ||
		change.game_version !== server.game_version ||
		change.loader_version !== server.loader_version
	return fills ? change : null
}

/**
 * Looks at a saved server the first time it is opened in a session, when it has no loader and no
 * game version, without blocking the page. Values recorded by Monolith on the server (its
 * manifest) are applied at once, filling only what is empty, and announced with a notification.
 * Values guessed from the server's files are only offered to `offer`, which asks the user.
 *
 * `detect` looks at the server when the user asks for it, and always offers what it finds.
 */
export function useInstallationDiscovery(
	server: Ref<SshServer | undefined>,
	offer: (found: SshDetectedInstallation) => void,
) {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()
	const detecting = ref(false)

	async function detect() {
		const current = server.value
		if (!current || detecting.value) return
		detecting.value = true
		try {
			const found = await detectSshInstallation(current.id)
			if (found.loader || found.game_version || found.loader_version) {
				offer(found)
			} else {
				addNotification({
					type: 'info',
					title: formatMessage(messages.detectNothing),
					text: formatMessage(messages.detectNothingText),
				})
			}
		} catch (error) {
			addNotification({
				type: 'error',
				title: formatMessage(messages.detectFailed),
				text: describeSshError(error, formatMessage),
			})
		} finally {
			detecting.value = false
		}
	}

	async function discover(current: SshServer) {
		discoveredServers.add(current.id)
		try {
			const found = await detectSshInstallation(current.id)
			if (!found.loader && !found.game_version && !found.loader_version) return
			const fill = fillEmptyInstallationFields(current, found)
			if (!isFromManifest(found) || !fill) {
				offer(found)
				return
			}
			await setSshInstallation(current.id, fill)
			addNotification({
				type: 'success',
				title: formatMessage(messages.loadedTitle),
				text: formatMessage(messages.loadedText, {
					server: current.name,
					platform: platformLabel(fill.loader, fill.game_version),
				}),
			})
			void invalidateSshServerInstallation(queryClient, current.id)
		} catch (error) {
			if (isSshConnectionProblem(error)) discoveredServers.delete(current.id)
		}
	}

	watch(
		server,
		(current) => {
			if (
				current &&
				!current.loader &&
				!current.game_version &&
				current.capabilities?.sftp !== false &&
				!discoveredServers.has(current.id)
			) {
				void discover(current)
			}
		},
		{ immediate: true },
	)

	return { detect, detecting }
}
