import { listSshBackups } from '@/platform/app-lib/ssh-backups/commands'

export const sshBackupKeys = {
	all: (serverId: string) => ['ssh-server-backups', serverId] as const,
	list: (serverId: string) => [...sshBackupKeys.all(serverId), 'list'] as const,
}

/**
 * The backups of a server. They are kept on this computer, so reading them needs no connection
 * to the server and works while the system reports being offline.
 */
export const sshBackupsQueryOptions = (serverId: string, enabled: boolean) => ({
	networkMode: 'always' as const,
	queryKey: sshBackupKeys.list(serverId),
	queryFn: () => listSshBackups(serverId),
	enabled,
	staleTime: 30_000,
	retry: false,
})
