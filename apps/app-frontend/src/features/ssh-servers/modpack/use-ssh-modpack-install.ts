import {
	defineMessages,
	formatLoaderLabel,
	injectNotificationManager,
	useVIntl,
} from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'

import { installSshModpack, unlinkSshModpack } from '@/platform/app-lib/ssh-content/commands'
import type {
	SshModpackInstallReport,
	SshModpackInstallRequest,
} from '@/platform/app-lib/ssh-content/types'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import { useSshFailureNotifier } from '../error-messages'
import { invalidateSshServerInstallation } from '../queries'
import { useSshOperationTracker } from '../use-operation-progress'

const messages = defineMessages({
	installing: {
		id: 'app.ssh-servers.modpack.installing',
		defaultMessage: 'Installing {name}',
	},
	installedTitle: {
		id: 'app.ssh-servers.modpack.installed-title',
		defaultMessage: 'Modpack installed',
	},
	installedText: {
		id: 'app.ssh-servers.modpack.installed-text',
		defaultMessage:
			'{name} is set up on {server} with {count, plural, one {# item} other {# items}}. Restart the server on your host to run it, since Monolith cannot restart it.',
	},
	manualDownloadsTitle: {
		id: 'app.ssh-servers.modpack.manual-downloads-title',
		defaultMessage: 'Some files need a manual download',
	},
	manualDownloadsText: {
		id: 'app.ssh-servers.modpack.manual-downloads-text',
		defaultMessage:
			'The authors of these files only allow downloading them from CurseForge, so they were left out: {files}',
	},
	loaderNeedsInstall: {
		id: 'app.ssh-servers.modpack.loader-needs-install',
		defaultMessage:
			' {platform} could not be installed from here, so install it on your host before you restart the server.',
	},
	installFailed: {
		id: 'app.ssh-servers.modpack.install-failed',
		defaultMessage: 'Failed to install the modpack',
	},
	unlinkFailed: {
		id: 'app.ssh-servers.modpack.unlink-failed',
		defaultMessage: 'Failed to unlink the modpack',
	},
})

/**
 * Setting a self-hosted server up from a modpack, and unlinking it again. Installing runs as one
 * operation that the download manager shows and can stop, and refreshes everything that depends on
 * what the server runs and holds.
 */
export function useSshModpackInstall() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()
	const { runTracked } = useSshOperationTracker()
	const notifyFailure = useSshFailureNotifier()

	/** Resolves to the report, or to `undefined` when the install failed or was cancelled. */
	async function installModpack(
		server: SshServer,
		name: string,
		request: SshModpackInstallRequest,
	): Promise<SshModpackInstallReport | undefined> {
		try {
			const report = await runTracked(
				{ server, label: formatMessage(messages.installing, { name }) },
				(operationId, onProgress) => installSshModpack(server.id, request, operationId, onProgress),
			)
			addNotification({
				type: report.loader_unsupported ? 'warning' : 'success',
				title: formatMessage(messages.installedTitle),
				text:
					formatMessage(messages.installedText, {
						name: report.name,
						server: server.name,
						count: report.content + report.files,
					}) +
					(report.loader_unsupported
						? formatMessage(messages.loaderNeedsInstall, {
								platform: [
									formatLoaderLabel(report.loader),
									report.loader_version,
									report.game_version,
								]
									.filter(Boolean)
									.join(' '),
							})
						: ''),
			})
			if (report.manual_downloads.length > 0) {
				addNotification({
					type: 'warning',
					title: formatMessage(messages.manualDownloadsTitle),
					text: formatMessage(messages.manualDownloadsText, {
						files: report.manual_downloads.map((file) => `${file.name} (${file.url})`).join(', '),
					}),
				})
			}
			return report
		} catch (error) {
			notifyFailure(formatMessage(messages.installFailed), error)
			return undefined
		} finally {
			void invalidateSshServerInstallation(queryClient, server.id)
		}
	}

	/** Resolves to whether the server is no longer linked to its modpack. */
	async function unlinkModpack(server: SshServer): Promise<boolean> {
		try {
			await unlinkSshModpack(server.id)
			return true
		} catch (error) {
			notifyFailure(formatMessage(messages.unlinkFailed), error)
			return false
		} finally {
			void invalidateSshServerInstallation(queryClient, server.id)
		}
	}

	return { installModpack, unlinkModpack }
}
