import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { ref } from 'vue'

import { injectServerInvites } from '@/features/server-invites/context'
import { serverInviteKeys } from '@/features/server-invites/queries'
import { createServerInvite, publishServerUpdate } from '@/platform/app-lib/server-invites/commands'
import { pickSavePath } from '@/platform/native-paths'

import { sshErrorCode, useSshFailureNotifier } from '../error-messages'
import { sshServerKeys } from '../queries'
import { useSshOperationTracker } from '../use-operation-progress'

type PushResult = 'published' | 'review-required' | 'failed'

type Server = { id: string; name: string }

const CONFIG_REVIEW_REQUIRED = 'invite_config_review_required'

const messages = defineMessages({
	sharing: { id: 'app.ssh-servers.play.sharing', defaultMessage: 'Making an invite for {name}' },
	publishing: {
		id: 'app.ssh-servers.play.publishing',
		defaultMessage: 'Publishing the update of {name}',
	},
	inviteFileName: { id: 'app.ssh-servers.play.invite-file-name', defaultMessage: '{name} invite' },
	shared: { id: 'app.ssh-servers.play.shared', defaultMessage: 'Invite saved' },
	sharedText: {
		id: 'app.ssh-servers.play.shared-text',
		defaultMessage: 'Players open the file in Monolith to join {name}.',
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
				await runTracked(
					{ server, label: formatMessage(messages.sharing, { name: server.name }) },
					(operationId, onProgress) =>
						createServerInvite(server.id, destination, operationId, onProgress),
				)
				addNotification({
					title: formatMessage(messages.shared),
					text: formatMessage(messages.sharedText, { name: server.name }),
					type: 'success',
				})
			} catch (error) {
				fail(formatMessage(messages.shareFailed), error)
			}
		})
	}

	function push(server: Server) {
		return run<PushResult>('push', async () => {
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
				return 'published'
			} catch (error) {
				if (sshErrorCode(error) === CONFIG_REVIEW_REQUIRED) return 'review-required'
				fail(formatMessage(messages.publishFailed), error)
				return 'failed'
			} finally {
				refreshState(server)
			}
		})
	}

	return { pending, play, share, push }
}
