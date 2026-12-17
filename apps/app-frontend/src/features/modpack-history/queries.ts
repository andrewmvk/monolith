import type { QueryClient } from '@tanstack/vue-query'

import { sshBackupKeys } from '@/features/ssh-servers/backups/queries'
import { invalidateSshServerInstallation } from '@/features/ssh-servers/queries'
import { instanceKeys } from '@/pages/instance/query-options'
import {
	getModpackHistory,
	refreshModpackHistory,
} from '@/platform/app-lib/modpack-history/commands'
import type { ModpackOwner } from '@/platform/app-lib/modpack-history/types'

export const modpackHistoryKeys = {
	all: ['modpack-history'] as const,
	owner: (owner: ModpackOwner) => [...modpackHistoryKeys.all, owner.kind, owner.id] as const,
	stored: (owner: ModpackOwner) => [...modpackHistoryKeys.owner(owner), 'stored'] as const,
	reconciled: (owner: ModpackOwner) => [...modpackHistoryKeys.owner(owner), 'reconciled'] as const,
}

export const storedModpackHistoryQueryOptions = (owner: ModpackOwner) => ({
	networkMode: 'always' as const,
	queryKey: modpackHistoryKeys.stored(owner),
	queryFn: () => getModpackHistory(owner),
	staleTime: 10_000,
	retry: false,
})

export const reconciledModpackHistoryQueryOptions = (owner: ModpackOwner) => ({
	networkMode: 'always' as const,
	queryKey: modpackHistoryKeys.reconciled(owner),
	queryFn: () => refreshModpackHistory(owner),
	staleTime: 30_000,
	gcTime: 60_000,
	refetchOnWindowFocus: false,
	retry: false,
})

export function invalidateModpackHistory(queryClient: QueryClient) {
	return queryClient.invalidateQueries({ queryKey: modpackHistoryKeys.all })
}

export function invalidateModpackOwner(queryClient: QueryClient, owner: ModpackOwner) {
	void invalidateModpackHistory(queryClient)
	if (owner.kind === 'ssh_server') {
		void invalidateSshServerInstallation(queryClient, owner.id)
		void queryClient.invalidateQueries({ queryKey: sshBackupKeys.all(owner.id) })
		return
	}
	void queryClient.invalidateQueries({ queryKey: instanceKeys.all })
	void queryClient.invalidateQueries({ queryKey: ['linkedModpackInfo', owner.id] })
	void queryClient.invalidateQueries({ queryKey: instanceKeys.linkedContent(owner.id) })
}
