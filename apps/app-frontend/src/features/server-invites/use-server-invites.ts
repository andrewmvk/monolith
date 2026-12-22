import {
	defineMessages,
	injectNotificationManager,
	injectPopupNotificationManager,
	useDebugLogger,
	useVIntl,
} from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { reactive, type Ref } from 'vue'
import { useRouter } from 'vue-router'

import { handleSevereError } from '@/composables/use-error.js'
import { injectInstanceLaunchState } from '@/features/instances/launch-state'
import { useSshOperationTracker } from '@/features/ssh-servers/use-operation-progress'
import { toError } from '@/helpers/errors'
import {
	install_create_modpack_instance,
	installJobInstanceId,
	wait_for_install_job,
} from '@/helpers/install'
import { get as getInstance, getInstanceIconUrl } from '@/helpers/instance'
import { get_by_instance_id } from '@/helpers/process'
import { ensureManagedServerWorldExists, start_join_server } from '@/helpers/worlds'
import { instanceKeys } from '@/pages/instance/query-options'
import {
	applyServerInviteConfig,
	checkServerInviteUpdate,
	getServerInvite,
	installServerInviteUpdate,
	linkServerInvite,
	prepareServerInvite,
	prepareServerInviteUpdate,
	readServerInvite,
	stageOwnServerInvite,
} from '@/platform/app-lib/server-invites/commands'
import type {
	InviteCheck,
	InvitePreview,
	InviteUpdate,
} from '@/platform/app-lib/server-invites/types'
import { pickLocalPaths } from '@/platform/native-paths'
import { injectAppEvents } from '@/providers/app-events'

import { automaticConfigRequest, type ConfigApplyRequest } from './config-apply'
import type { LaunchAction } from './context'
import { serverInviteKeys } from './queries'

export type UpdateMode = 'play' | 'update'

export interface UpdateOffer {
	update: InviteUpdate
	mode: UpdateMode
	confirm: (config?: ConfigApplyRequest) => Promise<void>
	playAsIs?: () => Promise<void>
}

export interface InviteModals {
	/** Asks the player to review an invite before it is installed. */
	showJoin: (preview: InvitePreview, confirm: () => Promise<void>) => void
	showUpdate: (offer: UpdateOffer) => void
}

const messages = defineMessages({
	updated: {
		id: 'server-invites.toast.updated',
		defaultMessage: '{server} was updated',
	},
	updatedText: {
		id: 'server-invites.toast.updated-text',
		defaultMessage: 'Its content now matches revision {revision} of the server.',
	},
	updateCheckFailed: {
		id: 'server-invites.toast.update-check-failed',
		defaultMessage: 'Could not check {server} for updates',
	},
	upToDate: {
		id: 'server-invites.toast.up-to-date',
		defaultMessage: '{server} is up to date',
	},
	upToDateText: {
		id: 'server-invites.toast.up-to-date-text',
		defaultMessage: 'You have revision {revision}.',
	},
	upToDateLatestText: {
		id: 'server-invites.toast.up-to-date-latest-text',
		defaultMessage: 'You have revision {revision}. The latest published revision is {latest}.',
	},
	stopToUpdate: {
		id: 'server-invites.toast.stop-to-update',
		defaultMessage: 'Stop the game to update',
	},
	alreadyJoined: {
		id: 'server-invites.toast.already-joined',
		defaultMessage: 'You already joined {server}',
	},
	notAnInvite: {
		id: 'server-invites.toast.not-an-invite',
		defaultMessage: 'This file is not an invite to a server.',
	},
	preparing: {
		id: 'server-invites.operation.preparing',
		defaultMessage: 'Preparing {name}',
	},
	preparingText: {
		id: 'server-invites.operation.preparing-text',
		defaultMessage: '{modpack} is being downloaded.',
	},
	configPending: {
		id: 'server-invites.toast.config-pending',
		defaultMessage: 'Config files need your choice',
	},
	configPendingText: {
		id: 'server-invites.toast.config-pending-text',
		defaultMessage:
			'{server} was updated. {count, plural, one {# config file you edited was} other {# config files you edited were}} not changed. Review {count, plural, one {it} other {them}} in the settings of the instance.',
	},
	configFailed: {
		id: 'server-invites.toast.config-failed',
		defaultMessage: 'Some config files could not be updated',
	},
	configFailedText: {
		id: 'server-invites.toast.config-failed-text',
		defaultMessage:
			'{count, plural, one {# config file} other {# config files}} of {server} could not be written.',
	},
	configSkipped: {
		id: 'server-invites.toast.config-skipped',
		defaultMessage: 'Some config files were left alone',
	},
	configSkippedText: {
		id: 'server-invites.toast.config-skipped-text',
		defaultMessage:
			'{count, plural, one {# config file} other {# config files}} of {server} {count, plural, one {is a link or not a regular file, so it was} other {are links or not regular files, so they were}} not changed.',
	},
})

function stagedPathOf(preview: InvitePreview) {
	if (!preview.staged_path) throw new Error('The invite has not been prepared.')
	return preview.staged_path
}

/**
 * Joins self-hosted servers from invites and keeps the instances they made up to date, without any
 * account: invites are files, and updates are fetched from the link an invite carries.
 */
export function useServerInvites(modals: Ref<InviteModals | undefined>) {
	const debug = useDebugLogger('ServerInvites')
	const { formatMessage } = useVIntl()
	const { handleError, addNotification } = injectNotificationManager()
	const popupNotifications = injectPopupNotificationManager()
	const appEvents = injectAppEvents()
	const queryClient = useQueryClient()
	const router = useRouter()
	const instanceLaunch = injectInstanceLaunchState()
	const { runTracked } = useSshOperationTracker()
	const checking = reactive(new Set<string>())

	function refresh() {
		void queryClient.invalidateQueries({ queryKey: serverInviteKeys.all })
		void queryClient.invalidateQueries({ queryKey: instanceKeys.all })
	}

	const wholePaths = new WeakMap<InvitePreview, string>()

	/**
	 * The pack that gets installed: the whole one for a new instance, for which the app downloads the
	 * modpack the invite is built on, or the change for an instance that exists.
	 */
	async function wholePathOf(preview: InvitePreview) {
		const staged = stagedPathOf(preview)
		if (preview.whole) return staged
		const known = wholePaths.get(preview)
		if (known) return known
		if (preview.modpack && !preview.instance_id) {
			addNotification({
				title: formatMessage(messages.preparing, { name: preview.server_name }),
				text: formatMessage(messages.preparingText, { modpack: preview.modpack.name }),
				type: 'info',
			})
		}
		const whole = await prepareServerInvite(staged)
		wholePaths.set(preview, whole)
		return whole
	}

	async function finishLink(instanceId: string, preview: InvitePreview) {
		await linkServerInvite(instanceId, await wholePathOf(preview))
		await ensureManagedServerWorldExists(instanceId, preview.server_name, preview.address)
		refresh()
	}

	async function installNew(preview: InvitePreview) {
		const job = await install_create_modpack_instance(
			{ type: 'fromFile', path: await wholePathOf(preview) },
			{ name: preview.server_name },
		)
		const instanceId = installJobInstanceId(job)
		if (!instanceId) throw new Error('The instance could not be created.')
		await wait_for_install_job(appEvents, job.job_id)
		await finishLink(instanceId, preview)
		return instanceId
	}

	async function installUpdatePack(instanceId: string, preview: InvitePreview) {
		const job = await installServerInviteUpdate(instanceId, await wholePathOf(preview))
		await wait_for_install_job(appEvents, job.job_id)
	}

	async function openAndLaunch(instanceId: string, address: string) {
		await instanceLaunch.run(instanceId, async () => {
			await router.push(`/instance/${encodeURIComponent(instanceId)}`)
			const processes = await get_by_instance_id(instanceId)
			queryClient.setQueryData(
				instanceKeys.processes(instanceId),
				Array.isArray(processes) ? processes : [],
			)
			if (Array.isArray(processes) && processes.length) return
			try {
				await start_join_server(instanceId, address)
			} catch (error) {
				handleSevereError(error, { instanceId })
				return
			}
			queryClient.setQueryData(instanceKeys.processes(instanceId), [true])
		})
	}

	async function launchWhenReady(instanceId: string) {
		const link = await getServerInvite(instanceId)
		const instance = await getInstance(instanceId)
		if (!link || !instance || instance.quarantined || instance.install_stage !== 'installed') {
			return
		}
		await openAndLaunch(instanceId, link.address)
	}

	async function offerPlay(instanceId: string, name: string) {
		const instance = await getInstance(instanceId)
		popupNotifications.addPopupNotification({
			contentType: 'toast',
			type: 'instance-ready',
			title: name,
			entityName: name,
			entityIconUrl: getInstanceIconUrl(instance?.icon_path),
			onLaunch: () => launchWhenReady(instanceId).catch((error) => handleError(toError(error))),
			onOpenInstance: async () => {
				await router.push(`/instance/${encodeURIComponent(instanceId)}`)
			},
			autoCloseMs: null,
		})
	}

	async function applyConfig(instanceId: string, server: string, config: ConfigApplyRequest) {
		const report = await applyServerInviteConfig(instanceId, config.bundle, config.choices)
		if (report.pending > 0) {
			addNotification({
				title: formatMessage(messages.configPending),
				text: formatMessage(messages.configPendingText, { server, count: report.pending }),
				type: 'info',
			})
		}
		if (report.failed > 0) {
			addNotification({
				title: formatMessage(messages.configFailed),
				text: formatMessage(messages.configFailedText, { server, count: report.failed }),
				type: 'warning',
			})
		}
		if (report.skipped > 0) {
			addNotification({
				title: formatMessage(messages.configSkipped),
				text: formatMessage(messages.configSkippedText, { server, count: report.skipped }),
				type: 'warning',
			})
		}
		refresh()
	}

	/**
	 * Installs an update, then records it as installed whatever happens to its config files, which
	 * are applied afterwards and keep what they could not apply waiting for a retry.
	 */
	async function runUpdate(
		instanceId: string,
		preview: InvitePreview,
		options: { announce?: boolean; config?: ConfigApplyRequest } = {},
	) {
		let installed: InvitePreview
		try {
			installed = preview.staged_path
				? preview
				: await prepareServerInviteUpdate(instanceId, preview.revision)
			await installUpdatePack(instanceId, installed)
			await finishLink(instanceId, installed)
		} catch (error) {
			handleError(toError(error))
			throw error
		}
		if (options.config) {
			try {
				await applyConfig(instanceId, installed.server_name, options.config)
			} catch (error) {
				handleError(toError(error))
				refresh()
			}
		}
		if (options.announce) {
			addNotification({
				title: formatMessage(messages.updated, { server: installed.server_name }),
				text: formatMessage(messages.updatedText, { revision: installed.revision }),
				type: 'success',
			})
		}
	}

	function installAutomatically(instanceId: string, update: InviteUpdate) {
		return runUpdate(instanceId, update.preview, {
			announce: true,
			config: automaticConfigRequest(update.config),
		})
	}

	async function handleFile(path: string) {
		if (!path.toLowerCase().endsWith('.mrpack')) return false
		let preview: InvitePreview | null
		try {
			preview = await readServerInvite(path)
		} catch (error) {
			handleError(toError(error))
			return true
		}
		if (!preview) return false
		const existing = preview.instance_id
		if (!existing) {
			modals.value?.showJoin(preview, async () => {
				try {
					const instanceId = await installNew(preview)
					await offerPlay(instanceId, preview.server_name)
					await router.push(`/instance/${encodeURIComponent(instanceId)}`)
				} catch (error) {
					handleError(toError(error))
				}
			})
			return true
		}
		if (preview.diffs.length === 0 || preview.revision <= (preview.installed_revision ?? 0)) {
			addNotification({
				title: formatMessage(messages.alreadyJoined, { server: preview.server_name }),
				text: '',
				type: 'info',
			})
			await router.push(`/instance/${encodeURIComponent(existing)}`)
			return true
		}
		modals.value?.showUpdate({
			update: { revision: preview.revision, preview, config: null },
			mode: 'update',
			confirm: () => runUpdate(existing, preview),
		})
		return true
	}

	async function pickAndJoin() {
		const [path] = await pickLocalPaths('files', ['mrpack'])
		if (!path) return
		if (!(await handleFile(path))) handleError(new Error(formatMessage(messages.notAnInvite)))
	}

	/**
	 * Looks at the update link of an invite instance because the player pressed Play. Resolves to
	 * whether the caller may launch now. When it does not, the update was offered, or failed, and
	 * any launch comes from the choices of the update modal. A link that cannot be reached never
	 * keeps the game from starting.
	 */
	async function beforePlay(instanceId: string, launch: LaunchAction) {
		const link = await getServerInvite(instanceId).catch(() => null)
		if (!link?.service_id) return true
		debug('checking for an update before play', instanceId)
		let update: InviteUpdate | null
		checking.add(instanceId)
		try {
			update = (await checkServerInviteUpdate(instanceId)).update
		} catch (error) {
			addNotification({
				title: formatMessage(messages.updateCheckFailed, { server: link.server_name }),
				text: toError(error).message,
				type: 'warning',
			})
			return true
		} finally {
			checking.delete(instanceId)
		}
		if (!update) return true
		if (link.auto_update) {
			try {
				await installAutomatically(instanceId, update)
			} catch {
				return false
			}
			return true
		}
		const found = update
		const launchSafely = async () => {
			try {
				await launch()
			} catch (error) {
				handleSevereError(error, { instanceId })
			}
		}
		modals.value?.showUpdate({
			update: found,
			mode: 'play',
			confirm: async (config) => {
				await runUpdate(instanceId, found.preview, { config })
				await launchSafely()
			},
			playAsIs: launchSafely,
		})
		return false
	}

	async function checkForUpdate(instanceId: string) {
		if (checking.has(instanceId)) return
		checking.add(instanceId)
		try {
			const link = await getServerInvite(instanceId).catch(() => null)
			if (!link?.service_id) return
			const processes = await get_by_instance_id(instanceId).catch(() => [])
			if (Array.isArray(processes) && processes.length) {
				addNotification({ title: formatMessage(messages.stopToUpdate), text: '', type: 'info' })
				return
			}
			let check: InviteCheck
			try {
				check = await checkServerInviteUpdate(instanceId)
			} catch (error) {
				addNotification({
					title: formatMessage(messages.updateCheckFailed, { server: link.server_name }),
					text: toError(error).message,
					type: 'error',
				})
				return
			}
			const update = check.update
			if (!update) {
				addNotification({
					title: formatMessage(messages.upToDate, { server: link.server_name }),
					text:
						check.latest_revision === null
							? formatMessage(messages.upToDateText, { revision: link.revision })
							: formatMessage(messages.upToDateLatestText, {
									revision: link.revision,
									latest: check.latest_revision,
								}),
					type: 'success',
				})
				return
			}
			const found = update
			if (link.auto_update) {
				await installAutomatically(instanceId, found).catch(() => undefined)
				return
			}
			modals.value?.showUpdate({
				update: found,
				mode: 'update',
				confirm: (config) => runUpdate(instanceId, found.preview, { announce: true, config }),
			})
		} finally {
			checking.delete(instanceId)
		}
	}

	async function playInstance(instanceId: string, launch: LaunchAction) {
		try {
			if (await beforePlay(instanceId, launch)) await launch()
		} catch (error) {
			handleSevereError(error, { instanceId })
		}
	}

	async function playOwnServer(server: { id: string; name: string }) {
		try {
			const preview = await runTracked(
				{ server, label: formatMessage(messages.preparing, { name: server.name }) },
				(operationId, onProgress) => stageOwnServerInvite(server.id, operationId, onProgress),
			)
			const existing = preview.instance_id
			if (!existing) {
				const instanceId = await installNew(preview)
				await openAndLaunch(instanceId, preview.address)
				return
			}
			if (preview.diffs.length > 0) {
				modals.value?.showUpdate({
					update: { revision: preview.revision, preview, config: null },
					mode: 'play',
					confirm: async () => {
						await runUpdate(existing, preview)
						await openAndLaunch(existing, preview.address)
					},
				})
				return
			}
			await finishLink(existing, preview)
			await openAndLaunch(existing, preview.address)
		} catch (error) {
			handleError(toError(error))
		}
	}

	return {
		handleFile,
		pickAndJoin,
		beforePlay,
		checkForUpdate,
		isChecking: (instanceId: string) => checking.has(instanceId),
		playInstance,
		playOwnServer,
	}
}
