import { listSshFiles, readSshText } from '@/platform/app-lib/ssh-files/commands'

export const sshFileKeys = {
	all: (serverId: string) => ['ssh-server-files', serverId] as const,
	directories: (serverId: string) => [...sshFileKeys.all(serverId), 'directory'] as const,
	directory: (serverId: string, path: string) =>
		[...sshFileKeys.directories(serverId), path] as const,
	contents: (serverId: string) => [...sshFileKeys.all(serverId), 'content'] as const,
	content: (serverId: string, path: string) => [...sshFileKeys.contents(serverId), path] as const,
}

/**
 * A remote folder. The SFTP session is the app's own connection to a server the user runs, which
 * may be on the local network, so these run while the system reports being offline. A failure is
 * not retried: the connection problem state offers an explicit retry instead.
 */
export const sshDirectoryQueryOptions = (serverId: string, path: string) => ({
	networkMode: 'always' as const,
	queryKey: sshFileKeys.directory(serverId, path),
	queryFn: () => listSshFiles(serverId, path),
	staleTime: 30_000,
	retry: false,
})

/** A text file for the editor. It is kept for a few seconds so hovering a file can prefetch it. */
export const sshFileContentQueryOptions = (serverId: string, path: string) => ({
	networkMode: 'always' as const,
	queryKey: sshFileKeys.content(serverId, path),
	queryFn: () => readSshText(serverId, path),
	staleTime: 5_000,
	retry: false,
})
