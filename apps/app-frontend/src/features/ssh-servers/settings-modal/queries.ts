export const sshPropertiesKeys = {
	all: (serverId: string) => ['ssh-server-properties', serverId] as const,
}
