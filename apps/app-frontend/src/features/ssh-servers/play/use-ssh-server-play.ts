import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { ref } from 'vue'

import { injectServerInvites } from '@/features/server-invites/context'
import { serverInviteKeys } from '@/features/server-invites/queries'
import { createServerInvite, publishServerUpdate } from '@/platform/app-lib/server-invites/commands'
import { pickSavePath } from '@/platform/native-paths'

import { useSshFailureNotifier } from '../error-messages'
import { sshServerKeys } from '../queries'
import { useSshOperationTracker } from '../use-operation-progress'

type Server = { id: string; name: string }

const LEFT_OUT_SHOWN = 5

const messages = defineMessages({
	sharing: { id: 'app.ssh-servers.play.sharing', defaultMessage: 'Making an invite for {name}' },
	publishing: {
		id: 'app.ssh-servers.play.publishing',
		defaultMessage: 'Publishing the update of {name}',
	},
	inviteFileName: { id: 'app.ssh-servers.play.invite-file-name', defaultMessage: '{name} invite' },
	shared: { id: 'app.ssh-servers.play.shared', defaultMessage: 'Invite saved' },
	sharedModpackText: {
		id: 'app.ssh-servers.play.shared-modpack-text',
		defaultMessage: 'The invite for {name}, based on {modpack}, was saved.',
	},
	leftOutTitle: {
		id: 'app.ssh-servers.play.left-out-title',
		defaultMessage: 'Some files are not in the invite',
	},
	leftOutText: {
		id: 'app.ssh-servers.play.left-out-text',
		defaultMessage:
			'{count, plural, one {# file does} other {# files do}} not travel in an invite, so players have to get {count, plural, one {it} other {them}} another way: {files}',
	},
	leftOutMore: {
		id: 'app.ssh-servers.play.left-out-more',
		defaultMessage: '{files} and {count} more',
	},
	configLeftOutTitle: {
		id: 'app.ssh-servers.play.config-left-out-title',
		defaultMessage: 'Some config files are not in the update',
	},
	configLeftOutText: {
		id: 'app.ssh-servers.play.config-left-out-text',
		defaultMessage:
			'{count, plural, one {# config file you changed is} other {# config files you changed are}} too large or not text, so players keep the version they have: {files}',
	},
	sharedText: {
		id: 'app.ssh-servers.play.shared-text',
		defaultMessage: 'The invite for {name} was saved.',
	},
	shareFailed: {
		id: 'app.ssh-servers.play.share-failed',
		defaultMessage: 'Failed to make the invite',
	},
	published: { id: 'app.ssh-servers.play.published', defaultMessage: 'Update published' },
	publishedText: {
		id: 'app.ssh-servers.play.published-text',
		defaultMessage: 'Players get revision {revision} the next time they play or Monolith checks.',
	},
	publishFailed: {
		id: 'app.ssh-servers.play.publish-failed',
		defaultMessage: 'Failed to publish the update',
	},
})

/**
 * What the Play tab of a self-hosted server does: plays through the same flow players use, makes
 * invites, and publishes updates. Long work runs as an operation the download manager shows.
 */
export function useSshServerPlay() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const { runTracked } = useSshOperationTracker()
	const queryClient = useQueryClient()
	const invites = injectServerInvites()
	const pending = ref<'play' | 'share' | 'push' | undefined>()

	const fail = useSshFailureNotifier()

	async function run<T>(action: NonNullable<typeof pending.value>, work: () => Promise<T>) {
		if (pending.value) return undefined
		pending.value = action
		try {
			return await work()
		} finally {
			pending.value = undefined
		}
	}

	function listFiles(paths: string[]) {
		const files = paths.slice(0, LEFT_OUT_SHOWN).join(', ')
		const count = paths.length - LEFT_OUT_SHOWN
		return count > 0 ? formatMessage(messages.leftOutMore, { files, count }) : files
	}

	function refreshState(server: Server) {
		void queryClient.invalidateQueries({ queryKey: serverInviteKeys.state(server.id) })
		void queryClient.invalidateQueries({ queryKey: sshServerKeys.detail(server.id) })
		void queryClient.invalidateQueries({ queryKey: sshServerKeys.list() })
	}

	function play(server: Server) {
		return run('play', () => invites.playOwnServer(server))
	}

	function share(server: Server) {
		return run('share', async () => {
			const destination = await pickSavePath(
				`${formatMessage(messages.inviteFileName, { name: server.name })}.mrpack`,
			)
			if (!destination) return
			try {
				const exported = await runTracked(
					{ server, label: formatMessage(messages.sharing, { name: server.name }) },
					(operationId, onProgress) =>
						createServerInvite(server.id, destination, operationId, onProgress),
				)
				addNotification({
					title: formatMessage(messages.shared),
					text: exported.modpack
						? formatMessage(messages.sharedModpackText, {
								name: server.name,
								modpack: exported.modpack,
							})
						: formatMessage(messages.sharedText, { name: server.name }),
					type: 'success',
				})
				if (exported.left_out.length > 0) {
					addNotification({
						title: formatMessage(messages.leftOutTitle),
						text: formatMessage(messages.leftOutText, {
							count: exported.left_out.length,
							files: listFiles(exported.left_out.map((file) => file.path)),
						}),
						type: 'warning',
					})
				}
			} catch (error) {
				fail(formatMessage(messages.shareFailed), error)
			}
		})
	}

	function push(server: Server) {
		return run('push', async () => {
			try {
				const report = await runTracked(
					{ server, label: formatMessage(messages.publishing, { name: server.name }) },
					(operationId, onProgress) => publishServerUpdate(server.id, operationId, onProgress),
				)
				addNotification({
					title: formatMessage(messages.published),
					text: formatMessage(messages.publishedText, { revision: report.revision }),
					type: 'success',
				})
				if (report.config_left_out.length > 0) {
					addNotification({
						title: formatMessage(messages.configLeftOutTitle),
						text: formatMessage(messages.configLeftOutText, {
							count: report.config_left_out.length,
							files: listFiles(report.config_left_out),
						}),
						type: 'warning',
					})
				}
			} catch (error) {
				fail(formatMessage(messages.publishFailed), error)
			} finally {
				refreshState(server)
			}
		})
	}

	return { pending, play, share, push }
}
