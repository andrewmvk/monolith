import {
	defineMessages,
	formatLoaderLabel,
	injectNotificationManager,
	useVIntl,
} from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'

import { useModpackHistoryFailureNotifier } from '@/features/modpack-history/error-messages'
import {
	invalidateModpackHistory,
	invalidateModpackOwner,
} from '@/features/modpack-history/queries'
import {
	type ReviewResult,
	useModpackUpdateReview,
} from '@/features/modpack-history/use-modpack-update-review'
import {
	applyServerModpackUpdate,
	previewModpackUpdate,
} from '@/platform/app-lib/modpack-history/commands'
import type { ModpackChoices, ModpackUpdateSource } from '@/platform/app-lib/modpack-history/types'
import {
	installSshModpack,
	unlinkSshModpack,
	updateSshModpack,
} from '@/platform/app-lib/ssh-content/commands'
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
	updatedTitle: {
		id: 'app.ssh-servers.modpack.updated-title',
		defaultMessage: 'Modpack updated',
	},
	updating: {
		id: 'app.ssh-servers.modpack.updating',
		defaultMessage: 'Updating {name}',
	},
	comparing: {
		id: 'app.ssh-servers.modpack.comparing',
		defaultMessage: 'Comparing your changes with {name}',
	},
	updateFailed: {
		id: 'app.ssh-servers.modpack.update-failed',
		defaultMessage: 'Failed to update the modpack',
	},
	installedText: {
		id: 'app.ssh-servers.modpack.installed-text',
		defaultMessage:
			'{name} is set up on {server} with {count, plural, one {# item} other {# items}}.',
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
	serverJarWritten: {
		id: 'app.ssh-servers.modpack.server-jar-written',
		defaultMessage: ' {file} was written to the server.',
	},
	installerDownloaded: {
		id: 'app.ssh-servers.modpack.installer-downloaded',
		defaultMessage: ' The installer {file} is in the server folder: run it on your host.',
	},
	backupMade: {
		id: 'app.ssh-servers.modpack.backup-made',
		defaultMessage: ' The old files were saved in the backup "{name}".',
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
	const notifyHistoryFailure = useModpackHistoryFailureNotifier()
	const { reviewBeforeUpdate: reviewUpdate } = useModpackUpdateReview()

	function announceReport(
		server: SshServer,
		report: SshModpackInstallReport,
		title: typeof messages.installedTitle,
	) {
		addNotification({
			type: report.loader_unsupported ? 'warning' : 'success',
			title: formatMessage(title),
			text:
				formatMessage(messages.installedText, {
					name: report.name,
					server: server.name,
					count: report.content + report.files,
				}) +
				(report.server_jar
					? formatMessage(messages.serverJarWritten, { file: report.server_jar })
					: '') +
				(report.installer_jar
					? formatMessage(messages.installerDownloaded, { file: report.installer_jar })
					: '') +
				(report.backup ? formatMessage(messages.backupMade, { name: report.backup }) : '') +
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
	}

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
			announceReport(server, report, messages.installedTitle)
			return report
		} catch (error) {
			notifyFailure(formatMessage(messages.installFailed), error)
			return undefined
		} finally {
			void invalidateSshServerInstallation(queryClient, server.id)
		}
	}

	/** Puts a new version of the linked modpack on the server without clearing it. */
	async function updateLinkedModpack(
		server: SshServer,
		name: string,
		request: SshModpackInstallRequest,
	): Promise<SshModpackInstallReport | undefined> {
		try {
			const report = await runTracked(
				{ server, label: formatMessage(messages.updating, { name }) },
				(operationId, onProgress) => updateSshModpack(server.id, request, operationId, onProgress),
			)
			announceReport(server, report, messages.updatedTitle)
			return report
		} catch (error) {
			notifyFailure(formatMessage(messages.updateFailed), error)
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
			void invalidateModpackHistory(queryClient)
		}
	}

	async function applyUpdate(
		server: SshServer,
		source: ModpackUpdateSource,
		choices: ModpackChoices,
	): Promise<void> {
		const name = server.modpack?.name ?? server.name
		try {
			const report = await runTracked(
				{ server, label: formatMessage(messages.updating, { name }) },
				(operationId, onProgress) =>
					applyServerModpackUpdate(
						server.id,
						{ source, choices, install_server: true },
						operationId,
						onProgress,
					),
			)
			announceReport(server, report, messages.updatedTitle)
		} catch (error) {
			notifyHistoryFailure(formatMessage(messages.updateFailed), error)
		} finally {
			invalidateModpackOwner(queryClient, { kind: 'ssh_server', id: server.id })
		}
	}

	async function reviewBeforeUpdate(
		server: SshServer,
		source: ModpackUpdateSource,
	): Promise<ReviewResult> {
		const name = server.modpack?.name ?? server.name
		return await reviewUpdate({
			packName: name,
			preview: () =>
				runTracked(
					{ server, label: formatMessage(messages.comparing, { name }) },
					(operationId, onProgress) =>
						previewModpackUpdate(
							{ kind: 'ssh_server', id: server.id },
							source,
							operationId,
							onProgress,
						),
				),
			apply: async (choices) => {
				await applyUpdate(server, source, choices)
			},
		})
	}

	return {
		installModpack,
		updateLinkedModpack,
		unlinkModpack,
		reviewBeforeUpdate,
	}
}
