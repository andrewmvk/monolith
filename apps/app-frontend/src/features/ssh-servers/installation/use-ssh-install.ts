import {
	defineMessages,
	formatLoaderLabel,
	injectNotificationManager,
	useVIntl,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'

import {
	installSshServer,
	listSshInstallPlatforms,
	setSshInstallation,
} from '@/platform/app-lib/ssh-install/commands'
import type {
	SshInstallationChange,
	SshInstallReport,
	SshPlatformSupport,
} from '@/platform/app-lib/ssh-install/types'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import { useSshFailureNotifier } from '../error-messages'
import { invalidateSshServerInstallation } from '../queries'
import { useSshOperationTracker } from '../use-operation-progress'

const messages = defineMessages({
	installing: {
		id: 'app.ssh-servers.installation.installing',
		defaultMessage: 'Installing {platform}',
	},
	installedTitle: {
		id: 'app.ssh-servers.installation.installed-title',
		defaultMessage: '{platform} installed',
	},
	installedText: {
		id: 'app.ssh-servers.installation.installed-text',
		defaultMessage: '{file} was written to {server}.',
	},
	installedWithScriptText: {
		id: 'app.ssh-servers.installation.installed-with-script-text',
		defaultMessage: '{file} and start.sh were written to {server}.',
	},
	installerDownloadedTitle: {
		id: 'app.ssh-servers.installation.installer-downloaded-title',
		defaultMessage: '{platform} installer downloaded',
	},
	installerDownloadedText: {
		id: 'app.ssh-servers.installation.installer-downloaded-text',
		defaultMessage: '{file} is in the folder of {server}. Run it on your host to finish.',
	},
	installerWithScriptText: {
		id: 'app.ssh-servers.installation.installer-with-script-text',
		defaultMessage:
			'{file} and a start.sh that runs it are in the folder of {server}. The first start installs the server.',
	},
	installFailed: {
		id: 'app.ssh-servers.installation.install-failed',
		defaultMessage: 'Failed to install {platform}',
	},
	savedTitle: {
		id: 'app.ssh-servers.installation.saved-title',
		defaultMessage: 'Installation saved',
	},
	savedText: {
		id: 'app.ssh-servers.installation.saved-text',
		defaultMessage:
			'{server} is now recorded as {platform}. Nothing on the server was changed; use Install to put this version on it.',
	},
	saveFailed: {
		id: 'app.ssh-servers.installation.save-failed',
		defaultMessage: 'Failed to save the installation',
	},
})

export function platformLabel(loader: string | null, gameVersion: string | null) {
	return [loader ? formatLoaderLabel(loader) : null, gameVersion].filter(Boolean).join(' ')
}

/** Which loaders can be installed on a server, and the reason for the ones that cannot. */
export function useSshInstallPlatforms() {
	const query = useQuery({
		networkMode: 'always' as const,
		queryKey: ['ssh-install', 'platforms'] as const,
		queryFn: listSshInstallPlatforms,
		staleTime: Infinity,
	})
	function supportFor(loader: string | null | undefined): SshPlatformSupport | undefined {
		return query.data.value?.find((entry) => entry.loader === loader)
	}
	return { platforms: query.data, supportFor }
}

/**
 * Putting the server jar of a loader on a self-hosted server, and recording the loader and versions
 * without touching it. Installing runs as one operation that the download manager shows and can
 * stop, and refreshes everything that depends on what the server runs.
 */
export function useSshInstall() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()
	const { runTracked } = useSshOperationTracker()
	const notifyFailure = useSshFailureNotifier()

	/** Resolves to the report, or to `undefined` when the install failed or was cancelled. */
	async function installServer(
		server: SshServer,
		change: SshInstallationChange,
	): Promise<SshInstallReport | undefined> {
		const label = platformLabel(change.loader, change.game_version)
		try {
			const report = await runTracked(
				{ server, label: formatMessage(messages.installing, { platform: label }) },
				(operationId, onProgress) => installSshServer(server.id, change, operationId, onProgress),
			)
			const values = { file: report.file_name, server: server.name }
			if (report.installer_only) {
				addNotification({
					type: 'info',
					title: formatMessage(messages.installerDownloadedTitle, { platform: label }),
					text: formatMessage(
						report.start_script
							? messages.installerWithScriptText
							: messages.installerDownloadedText,
						values,
					),
				})
			} else {
				addNotification({
					type: 'success',
					title: formatMessage(messages.installedTitle, { platform: label }),
					text: formatMessage(
						report.start_script ? messages.installedWithScriptText : messages.installedText,
						values,
					),
				})
			}
			return report
		} catch (error) {
			notifyFailure(formatMessage(messages.installFailed, { platform: label }), error)
			return undefined
		} finally {
			void invalidateSshServerInstallation(queryClient, server.id)
		}
	}

	/** Records the loader and versions of a server, without changing anything on it. */
	async function saveInstallation(
		server: SshServer,
		change: SshInstallationChange,
	): Promise<boolean> {
		try {
			await setSshInstallation(server.id, change)
			addNotification({
				type: 'success',
				title: formatMessage(messages.savedTitle),
				text: formatMessage(messages.savedText, {
					server: server.name,
					platform: platformLabel(change.loader, change.game_version),
				}),
			})
			return true
		} catch (error) {
			notifyFailure(formatMessage(messages.saveFailed), error)
			return false
		} finally {
			void invalidateSshServerInstallation(queryClient, server.id)
		}
	}

	return { installServer, saveInstallation }
}
