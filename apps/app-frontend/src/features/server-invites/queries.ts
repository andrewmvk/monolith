import {
	getServerConfigSharing,
	getServerInvite,
	getServerInviteConfigPlan,
	getServerInviteState,
} from '@/platform/app-lib/server-invites/commands'

export const serverInviteKeys = {
	all: ['server-invites'] as const,
	link: (instanceId: string) => [...serverInviteKeys.all, 'link', instanceId] as const,
	state: (serverId: string) => [...serverInviteKeys.all, 'state', serverId] as const,
	configSharing: (serverId: string) =>
		[...serverInviteKeys.all, 'config-sharing', serverId] as const,
	configPlan: (instanceId: string) => [...serverInviteKeys.all, 'config-plan', instanceId] as const,
}

/** The invite an instance was made from, or `null` when it was not made from one. */
export const serverInviteLinkQueryOptions = (instanceId: string) => ({
	networkMode: 'always' as const,
	queryKey: serverInviteKeys.link(instanceId),
	queryFn: () => getServerInvite(instanceId),
	staleTime: 60_000,
})

export const serverInviteStateQueryOptions = (serverId: string) => ({
	networkMode: 'always' as const,
	queryKey: serverInviteKeys.state(serverId),
	queryFn: () => getServerInviteState(serverId),
	staleTime: 10_000,
})

export const serverInviteConfigPlanQueryOptions = (instanceId: string) => ({
	queryKey: serverInviteKeys.configPlan(instanceId),
	queryFn: () => getServerInviteConfigPlan(instanceId),
	staleTime: 0,
	gcTime: 0,
})

export const serverConfigSharingQueryOptions = (serverId: string, paths: string[]) => ({
	networkMode: 'always' as const,
	queryKey: [...serverInviteKeys.configSharing(serverId), paths] as const,
	queryFn: () => getServerConfigSharing(serverId, paths),
})
