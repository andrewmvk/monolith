import { useMutation, useQueryClient } from '@tanstack/vue-query'

import {
	createSshServer,
	deleteSshServer,
	trustSshHostKey,
	updateSshServer,
} from '@/platform/app-lib/ssh-servers/commands'
import type { SshServerDraft } from '@/platform/app-lib/ssh-servers/types'

import { sshServerKeys } from './queries'

/**
 * Mutations for saved SSH servers. Each one refreshes the server list and details. A server's icon
 * is looked up again in the background when its connection details change, since that takes a
 * connection. Errors are left to the caller, since the forms show them inline.
 */
export function useSshServerMutations() {
	const queryClient = useQueryClient()
	const refreshServers = () =>
		Promise.all([
			queryClient.invalidateQueries({ queryKey: sshServerKeys.list() }),
			queryClient.invalidateQueries({ queryKey: [...sshServerKeys.all, 'detail'] }),
		])
	const refreshIcon = (id: string) =>
		queryClient.invalidateQueries({ queryKey: sshServerKeys.icon(id) })

	const create = useMutation({
		networkMode: 'always' as const,
		mutationFn: (draft: SshServerDraft) => createSshServer(draft),
		onSuccess: refreshServers,
	})

	const update = useMutation({
		networkMode: 'always' as const,
		mutationFn: ({ id, draft }: { id: string; draft: SshServerDraft }) =>
			updateSshServer(id, draft),
		onSuccess: async (_server, { id }) => {
			await refreshServers()
			void refreshIcon(id)
		},
	})

	const remove = useMutation({
		networkMode: 'always' as const,
		mutationFn: (id: string) => deleteSshServer(id),
		onSuccess: async (_result, id) => {
			queryClient.removeQueries({ queryKey: sshServerKeys.icon(id) })
			queryClient.removeQueries({ queryKey: sshServerKeys.detail(id) })
			await refreshServers()
		},
	})

	const trustHostKey = useMutation({
		networkMode: 'always' as const,
		mutationFn: ({ id, fingerprint }: { id: string; fingerprint: string }) =>
			trustSshHostKey(id, fingerprint),
		onSuccess: async (_server, { id }) => {
			await refreshServers()
			void refreshIcon(id)
		},
	})

	return { create, update, remove, trustHostKey, refreshServers }
}
