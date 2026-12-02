import type { Archon, Labrinth } from '@modrinth/api-client'
import { MinecraftServerIcon } from '@modrinth/assets'
import {
	type BrowseInstallPlan,
	type BrowseSelectedProject,
	createContext,
	type CreationFlowContextValue,
	defineMessages,
	flushStoredServerAddonInstallQueue,
	getServerAddonInstallPlanProjectIds,
	getStoredServerAddonInstallQueue,
	getTargetInstallPreferences,
	injectModrinthClient,
	injectNotificationManager,
	injectServerOnboardingFlow,
	readStoredServerInstallQueue,
	resolveServerAddonInstallPlans,
	resolveServerPlatform,
	type ServerPlatform,
	type UpdateChannelPolicy,
	useServerContextRuntime,
	useServerPanelSync,
	useVIntl,
	waitForServerContextRuntimeReady,
	writeStoredServerInstallQueue,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type ComputedRef, nextTick, type Ref, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'

import { config as appConfig } from '@/config'
import { isCurseForgeId } from '@/features/curseforge/adapters'
import { parseSshBrowseServerId, SSH_BROWSE_WORLD_ID } from '@/features/ssh-servers/browse-context'
import { confirmDuplicateInstall } from '@/features/ssh-servers/content/duplicate-install'
import {
	buildInstalledIndex,
	type InstalledIndex,
} from '@/features/ssh-servers/content/installed-elsewhere'
import { sshContentKeys } from '@/features/ssh-servers/content/queries'
import { sshErrorCode } from '@/features/ssh-servers/error-messages'
import type { SshModpackTarget } from '@/features/ssh-servers/modpack/install-modpack-modal.vue'
import { sshServerQueryOptions } from '@/features/ssh-servers/queries'
import { useSshOperationTracker } from '@/features/ssh-servers/use-operation-progress'
import { useSshServerIcon } from '@/features/ssh-servers/use-ssh-server-icon'
import {
	installSshContent,
	listSshContent,
	resolveSshContent,
} from '@/platform/app-lib/ssh-content/commands'
import type { SshContent, SshInstallItem } from '@/platform/app-lib/ssh-content/types'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'
import { useBreadcrumbServerId } from '@/shared/breadcrumbs'

const messages = defineMessages({
	installingContent: {
		id: 'app.browse.server.installing-content',
		defaultMessage: 'Installing {count, plural, one {# item} other {# items}}',
	},
})

type ServerFlowFrom = 'onboarding' | 'reset-server'

type InstallableSearchResult = Labrinth.Search.v3.ResultSearchProject & {
	installing?: boolean
	installed?: boolean
}

export interface ServerModpackSelectionRequest {
	contentType?: string
	projectId: string
	versionId: string
	name: string
	iconUrl?: string
}

interface SshModpackModalHandle {
	show: (target: SshModpackTarget) => void | Promise<void>
}

interface ServerSetupModalHandle {
	show: () => void | Promise<void>
	hide: () => void
	ctx?: CreationFlowContextValue | null
}

/** What the browse pages show about the server they install into. */
export type ServerContextData = Pick<Archon.Servers.v0.Server, 'name' | 'upstream' | 'is_medal'>

function toSshContextData(server: SshServer | null | undefined): ServerContextData | null {
	return server ? { name: server.name, upstream: null, is_medal: false } : null
}

export interface ServerInstallContentContext {
	serverIdQuery: ComputedRef<string | null>
	/** Whether the server is a self-hosted one, reached over SFTP instead of Modrinth Hosting. */
	isSshServer: ComputedRef<boolean>
	/** The id of the self-hosted server, or null for any other server. */
	sshServerId: ComputedRef<string | null>
	worldIdQuery: ComputedRef<string | null>
	browseFrom: ComputedRef<string | null>
	serverFlowFrom: ComputedRef<ServerFlowFrom | null>
	isFromWorlds: ComputedRef<boolean>
	isServerContext: ComputedRef<boolean>
	isSetupServerContext: ComputedRef<boolean>
	effectiveServerWorldId: ComputedRef<string | null>
	serverContextServerData: ComputedRef<ServerContextData | null>
	/**
	 * The icon fields of the browse header. A self-hosted server supplies its own icon, which keeps
	 * the header from looking the server up on Modrinth Hosting.
	 */
	serverContextHeaderIcon: ComputedRef<{ iconSrc: string | null; skipServerIconLookup: boolean }>
	serverContextPlatform: ComputedRef<ServerPlatform>
	serverContentProjectIds: Ref<Set<string>>
	/** Installed content by slug and by title with author, for hints about the same mod from another site. */
	serverInstalledIndex: Ref<InstalledIndex>
	queuedServerInstallRootProjectIds: ComputedRef<Set<string>>
	queuedServerInstallProjectIds: ComputedRef<Set<string>>
	queuedServerInstallCount: ComputedRef<number>
	selectedServerInstallProjects: ComputedRef<BrowseSelectedProject[]>
	isInstallingQueuedServerInstalls: Ref<boolean>
	queuedInstallProgress: Ref<{ completed: number; total: number }>
	serverBackUrl: ComputedRef<string>
	serverBackLabel: ComputedRef<string>
	serverBrowseHeading: ComputedRef<string>
	clearQueuedServerInstalls: () => void
	removeQueuedServerInstall: (projectId: string) => void
	flushQueuedServerInstalls: () => Promise<boolean>
	discardQueuedServerInstallsAndBack: () => Promise<void>
	installQueuedServerInstallsAndBack: () => Promise<boolean>
	initServerContext: () => Promise<void>
	watchServerContextChanges: () => void
	getServerProjectVersions: (projectId: string) => Promise<{ id: string }[]>
	getServerUpdateChannel: () => Promise<UpdateChannelPolicy | undefined>
	enforceServerSetupRoute: (currentProjectType: string | undefined) => void
	getQueuedServerInstallPlans: () => Map<string, BrowseInstallPlan<InstallableSearchResult>>
	setQueuedServerInstallPlans: (
		plans: Map<string, BrowseInstallPlan<InstallableSearchResult>>,
	) => void
	resolveQueuedServerInstallPlan: (
		plan: BrowseInstallPlan<InstallableSearchResult>,
	) => Promise<void>
	activeServerModpackInstallProjectId: Ref<string | null>
	openServerModpackInstallFlow: (request: ServerModpackSelectionRequest) => Promise<void>
	onServerFlowHide: () => void
	onServerFlowBack: () => void
	handleServerModpackFlowCreate: (config: CreationFlowContextValue) => Promise<void>
	markServerProjectInstalled: (id: string) => void
}

export const [injectServerInstallContent, provideServerInstallContent] =
	createContext<ServerInstallContentContext>('Browse', 'serverInstallContent')

function readQueryString(value: unknown): string | null {
	if (Array.isArray(value)) return value[0] ?? null
	return typeof value === 'string' && value.length > 0 ? value : null
}

export function useServerInstallContent(opts: {
	serverSetupModalRef: Ref<ServerSetupModalHandle | null>
	/** The dialog that sets a self-hosted server up from a modpack. */
	sshModpackModalRef?: Ref<SshModpackModalHandle | null>
	/**
	 * Falls back to the server in the breadcrumb trail when the route has no `sid`, so pages reached
	 * from a server panel install to that server.
	 */
	inheritBreadcrumbServer?: boolean
}) {
	const { serverSetupModalRef, sshModpackModalRef } = opts
	const breadcrumbServerId = opts.inheritBreadcrumbServer ? useBreadcrumbServerId() : null
	const route = useRoute()
	const router = useRouter()
	const client = injectModrinthClient()
	const onboardingFlow = injectServerOnboardingFlow()
	const { handleError } = injectNotificationManager()
	const queryClient = useQueryClient()
	const { formatMessage } = useVIntl()
	const { runTracked } = useSshOperationTracker()

	const serverIdQuery = computed(
		() => readQueryString(route.query.sid) ?? breadcrumbServerId?.value ?? null,
	)
	const worldIdQuery = computed(() => readQueryString(route.query.wid))
	const browseFrom = computed(() => readQueryString(route.query.from))
	const serverFlowFrom = computed<ServerFlowFrom | null>(() =>
		browseFrom.value === 'onboarding' || browseFrom.value === 'reset-server'
			? browseFrom.value
			: null,
	)

	const isFromWorlds = computed(() => browseFrom.value === 'worlds')
	const isServerContext = computed(() => !!serverIdQuery.value)
	const isSetupServerContext = computed(() => !!serverIdQuery.value && !!serverFlowFrom.value)
	const sshServerId = computed(() => parseSshBrowseServerId(serverIdQuery.value))
	const isSshServer = computed(() => sshServerId.value !== null)
	const hostingServerId = computed(() => (isSshServer.value ? null : serverIdQuery.value))
	useServerContextRuntime(hostingServerId)
	const sshServerQuery = useQuery(
		computed(() => ({
			...sshServerQueryOptions(sshServerId.value ?? ''),
			enabled: isSshServer.value,
		})),
	)

	const serverContextWorldId = ref<string | null>(worldIdQuery.value)

	function getCachedServer(serverId: string): Archon.Servers.v0.Server | null {
		return (
			queryClient.getQueryData<Archon.Servers.v0.Server>(['servers', 'detail', serverId]) ??
			queryClient
				.getQueryData<Archon.Servers.v0.ServerGetResponse>(['servers'])
				?.servers.find((server) => server.server_id === serverId) ??
			null
		)
	}

	async function ensureServer(serverId: string): Promise<Archon.Servers.v0.Server> {
		return queryClient.ensureQueryData({
			queryKey: ['servers', 'detail', serverId],
			queryFn: () => client.archon.servers_v0.get(serverId),
			staleTime: 30_000,
		})
	}

	const initialServerId = hostingServerId.value
	const hostingServerData = ref<Archon.Servers.v0.Server | null>(
		initialServerId ? getCachedServer(initialServerId) : null,
	)
	const serverContextServerData = computed<ServerContextData | null>(() =>
		isSshServer.value ? toSshContextData(sshServerQuery.data.value) : hostingServerData.value,
	)
	const sshServerIcon = useSshServerIcon(sshServerId)
	const serverContextHeaderIcon = computed(() =>
		isSshServer.value
			? {
					iconSrc: sshServerIcon.value ?? MinecraftServerIcon,
					skipServerIconLookup: true,
				}
			: { iconSrc: null, skipServerIconLookup: false },
	)
	const serverContextContent = ref<Archon.Content.v1.Addons | null>(null)
	const serverContextPlatform = computed(() =>
		isSshServer.value
			? {
					loader: sshServerQuery.data.value?.loader ?? null,
					gameVersion: sshServerQuery.data.value?.game_version ?? null,
				}
			: resolveServerPlatform(hostingServerData.value, serverContextContent.value),
	)
	const serverContentProjectIds = ref<Set<string>>(new Set())
	const serverInstalledIndex = ref<InstalledIndex>(new Map())
	const queuedServerInstalls = ref<Map<string, BrowseInstallPlan<InstallableSearchResult>>>(
		new Map(),
	)
	const queuedServerInstallRootProjectIds = computed(
		() => new Set(queuedServerInstalls.value.keys()),
	)
	const queuedServerInstallProjectIds = computed(() =>
		getServerAddonInstallPlanProjectIds(queuedServerInstalls.value.values()),
	)
	const queuedServerInstallCount = computed(() => queuedServerInstalls.value.size)
	const selectedServerInstallProjects = computed<BrowseSelectedProject[]>(() =>
		Array.from(queuedServerInstalls.value.values()).map((plan) => ({
			id: plan.projectId,
			name: plan.project.name ?? 'Project',
			iconUrl: plan.project.icon_url ?? null,
		})),
	)
	const isInstallingQueuedServerInstalls = ref(false)
	const activeServerModpackInstallProjectId = ref<string | null>(null)
	const queuedInstallProgress = ref({ completed: 0, total: 0 })
	const effectiveServerWorldId = computed(() => worldIdQuery.value ?? serverContextWorldId.value)
	useServerPanelSync({
		serverId: hostingServerId,
		worldId: effectiveServerWorldId,
	})
	const serverBackUrl = computed(() => {
		const sid = serverIdQuery.value
		if (!sid) return '/hosting/manage'
		if (sshServerId.value)
			return `/hosting/manage/ssh/${encodeURIComponent(sshServerId.value)}/content`
		if (serverFlowFrom.value === 'onboarding') {
			return `/hosting/manage/${sid}?resumeModal=setup-type`
		}
		if (serverFlowFrom.value === 'reset-server') {
			return `/hosting/manage/${sid}?openSettings=installation`
		}
		return `/hosting/manage/${sid}/content`
	})
	const serverBackLabel = computed(() => {
		if (serverFlowFrom.value === 'onboarding') return 'Back to setup'
		if (serverFlowFrom.value === 'reset-server') return 'Cancel reset'
		return 'Back to server'
	})
	const serverBrowseHeading = computed(() => {
		if (serverFlowFrom.value === 'reset-server') {
			return 'Selecting content to install after reset'
		}
		return 'Installing content'
	})

	async function ensureServerFull(serverId: string) {
		return queryClient.fetchQuery({
			queryKey: ['servers', 'v1', 'detail', serverId],
			queryFn: () => client.archon.servers_v1.get(serverId),
			staleTime: 30_000,
		})
	}

	async function resolveServerContextWorldId(serverId: string) {
		if (parseSshBrowseServerId(serverId)) return SSH_BROWSE_WORLD_ID
		try {
			const server = await ensureServerFull(serverId)
			const activeWorld = server.worlds.find((world) => world.is_active)
			return activeWorld?.id ?? server.worlds[0]?.id ?? null
		} catch (err) {
			handleError(err as Error)
			return null
		}
	}

	async function refreshSshInstalledContent(serverId: string, sshId: string, worldId: string) {
		try {
			const content =
				queryClient.getQueryData<SshContent>(sshContentKeys.list(sshId)) ??
				(await listSshContent(sshId, 'local', crypto.randomUUID(), () => undefined))
			if (serverIdQuery.value !== serverId || effectiveServerWorldId.value !== worldId) return
			serverContentProjectIds.value = new Set(
				content.items
					.map((item) => item.project_id ?? item.project?.id)
					.filter((projectId): projectId is string => !!projectId),
			)
			serverInstalledIndex.value = buildInstalledIndex(content.items)
		} catch (err) {
			handleError(err as Error)
		}
	}

	async function refreshServerInstalledContent(serverId: string, worldId: string) {
		const sshId = parseSshBrowseServerId(serverId)
		if (sshId) return refreshSshInstalledContent(serverId, sshId, worldId)
		try {
			const content = await client.archon.content_v1.getAddons(serverId, worldId)
			if (serverIdQuery.value !== serverId || effectiveServerWorldId.value !== worldId) {
				return
			}
			serverContextContent.value = content
			const ids = new Set(
				(content.addons ?? [])
					.map((addon) => addon.project_id)
					.filter((projectId): projectId is string => !!projectId),
			)
			serverContentProjectIds.value = ids
		} catch (err) {
			handleError(err as Error)
		}
	}

	async function initServerContext() {
		const sid = serverIdQuery.value
		if (!sid) return

		try {
			if (sshServerId.value) {
				await queryClient.ensureQueryData(sshServerQueryOptions(sshServerId.value))
			} else {
				const server = await ensureServer(sid)
				if (serverIdQuery.value === sid) {
					hostingServerData.value = server
				}
			}
		} catch (err) {
			handleError(err as Error)
		}

		if (serverIdQuery.value !== sid) return

		let resolvedWorldId = effectiveServerWorldId.value
		if (!resolvedWorldId) {
			resolvedWorldId = await resolveServerContextWorldId(sid)
			if (serverIdQuery.value !== sid) return
			if (resolvedWorldId) {
				serverContextWorldId.value = resolvedWorldId
			}
		}

		if (resolvedWorldId) {
			queuedServerInstalls.value = readStoredServerInstallQueue(sid, resolvedWorldId)
			await refreshServerInstalledContent(sid, resolvedWorldId)
		}
	}

	function watchServerContextChanges() {
		watch([serverIdQuery, effectiveServerWorldId], async ([sid, wid], [prevSid, prevWid]) => {
			if (!sid) {
				serverContextWorldId.value = null
				hostingServerData.value = null
				serverContextContent.value = null
				serverContentProjectIds.value = new Set()
				setQueuedServerInstallPlans(new Map())
				return
			}

			if (sid !== prevSid) {
				serverContextContent.value = null
				serverContentProjectIds.value = new Set()
				queuedServerInstalls.value = readStoredServerInstallQueue(sid, wid)
				if (!parseSshBrowseServerId(sid)) {
					hostingServerData.value = getCachedServer(sid)
					try {
						const server = await ensureServer(sid)
						if (serverIdQuery.value === sid) {
							hostingServerData.value = server
						}
					} catch (err) {
						handleError(err as Error)
					}
				}
			}

			if (wid !== prevWid) {
				queuedServerInstalls.value = readStoredServerInstallQueue(sid, wid)
			}

			if (wid && (sid !== prevSid || wid !== prevWid)) {
				await refreshServerInstalledContent(sid, wid)
			}
		})
	}

	function enforceServerSetupRoute(currentProjectType: string | undefined) {
		if (
			!isSetupServerContext.value ||
			['modpack', 'mod', 'plugin', 'datapack'].includes(currentProjectType ?? '')
		)
			return
		router.replace({
			path: '/browse/modpack',
			query: route.query,
		})
	}

	async function getServerProjectVersions(projectId: string) {
		const versions = await client.labrinth.versions_v3.getProjectVersions(projectId)
		return versions.map((version) => ({ id: version.id }))
	}

	/**
	 * Release channel configured on the target world, used to avoid installing alpha or beta
	 * versions when the world is set to release.
	 */
	async function getServerUpdateChannel(): Promise<UpdateChannelPolicy | undefined> {
		const sid = serverIdQuery.value
		const wid = effectiveServerWorldId.value
		if (!sid) return undefined
		if (sshServerId.value) return 'release'

		const server = await ensureServerFull(sid)
		const world =
			server.worlds.find((world) => world.id === wid) ??
			server.worlds.find((world) => world.is_active) ??
			server.worlds[0]
		return world?.update_channel
	}

	async function openServerModpackInstallFlow(request: ServerModpackSelectionRequest) {
		if (!serverIdQuery.value || !effectiveServerWorldId.value) {
			throw new Error('Missing server context')
		}

		activeServerModpackInstallProjectId.value = request.projectId
		try {
			if (sshServerId.value) {
				const modal = sshModpackModalRef?.value
				if (!modal) throw new Error('The modpack dialog is unavailable')
				await modal.show({
					type: isCurseForgeId(request.projectId) ? 'curseforge' : 'modrinth',
					projectId: request.projectId,
					versionId: request.versionId,
					name: request.name,
					iconUrl: request.iconUrl,
				})
				onServerFlowHide()
				return
			}
			if (serverFlowFrom.value === 'onboarding') {
				await onboardingFlow.open({
					serverId: serverIdQuery.value,
					worldId: effectiveServerWorldId.value,
					siteUrl: appConfig.siteUrl,
					project: request,
					backToBrowse: true,
					onHide: onServerFlowHide,
				})
				return
			}

			const modalInstance = serverSetupModalRef.value
			if (!modalInstance) throw new Error('Server setup modal is unavailable')

			await modalInstance.show()
			await nextTick()

			const ctx = modalInstance.ctx
			if (!ctx) throw new Error('Server setup modal is unavailable')

			if (request.contentType && request.contentType !== 'modpack') {
				await ctx.selectProject(request.projectId, request.contentType, request.versionId)
				return
			}

			ctx.setupType.value = 'modpack'
			ctx.modpackSelection.value = {
				projectId: request.projectId,
				versionId: request.versionId,
				name: request.name,
				iconUrl: request.iconUrl,
			}
			ctx.modal.value?.setStage('final-config')
		} catch (error) {
			onServerFlowHide()
			throw error
		}
	}

	function onServerFlowHide() {
		activeServerModpackInstallProjectId.value = null
	}

	function clearQueuedServerInstalls() {
		setQueuedServerInstallPlans(new Map())
	}

	function removeQueuedServerInstall(projectId: string) {
		const nextPlans = new Map(queuedServerInstalls.value)
		nextPlans.delete(projectId)
		setQueuedServerInstallPlans(nextPlans)
	}

	function setStoredServerInstallPlans(
		serverId: string,
		worldId: string,
		plans: Map<string, BrowseInstallPlan<InstallableSearchResult>>,
	) {
		if (serverId === serverIdQuery.value && worldId === effectiveServerWorldId.value) {
			queuedServerInstalls.value = plans
		}
		writeStoredServerInstallQueue(serverId, worldId, plans)
	}

	function toResolvePreferences(
		preferences?: BrowseInstallPlan<InstallableSearchResult>['preferences'],
	): Labrinth.Content.v3.ResolutionPreferences {
		return {
			game_versions: preferences?.gameVersions,
			loaders: preferences?.loaders,
		}
	}

	async function resolveAddonPlan(
		plan: BrowseInstallPlan<InstallableSearchResult>,
		existingProjectIds: string[],
	) {
		const target = getTargetInstallPreferences(
			{
				gameVersion: serverContextPlatform.value.gameVersion,
				loader: serverContextPlatform.value.loader,
			},
			plan.contentType,
		)
		if (sshServerId.value) {
			const resolved = await resolveSshContent(sshServerId.value, {
				project_id: plan.projectId,
				version_id: plan.versionId,
				content_type: plan.contentType as Labrinth.Content.v3.ContentType,
				selected: toResolvePreferences(plan.preferences),
				existing_project_ids: existingProjectIds,
			})
			return [resolved.primary, ...resolved.dependencies].map((item) => ({
				projectId: item.project_id,
				versionId: item.version_id,
			}))
		}
		const resolved = await client.labrinth.content_v3.resolve({
			project_id: plan.projectId,
			version_id: plan.versionId,
			content_type: plan.contentType as Labrinth.Content.v3.ContentType,
			selected: toResolvePreferences(plan.preferences),
			target: toResolvePreferences(target),
			existing_project_ids: existingProjectIds,
			update_channel: await getServerUpdateChannel(),
		})

		return [resolved.primary, ...resolved.dependencies].map((item) => ({
			projectId: item.project_id,
			versionId: item.version_id,
		}))
	}

	async function resolveQueuedServerInstallPlan(plan: BrowseInstallPlan<InstallableSearchResult>) {
		const resolvedContent = await resolveAddonPlan(plan, Array.from(serverContentProjectIds.value))
		const storedPlan = queuedServerInstalls.value.get(plan.projectId)
		if (!storedPlan || storedPlan.versionId !== plan.versionId) return

		const nextPlans = new Map(queuedServerInstalls.value)
		nextPlans.set(plan.projectId, { ...storedPlan, resolvedContent })
		setQueuedServerInstallPlans(nextPlans)
	}

	async function resolveQueuedAddonPlans(plans: BrowseInstallPlan<InstallableSearchResult>[]) {
		return await resolveServerAddonInstallPlans({
			plans,
			existingProjectIds: serverContentProjectIds.value,
			resolvePlan: resolveAddonPlan,
		})
	}

	async function flushQueuedServerInstalls(
		serverId: string | null = serverIdQuery.value,
		worldId: string | null = effectiveServerWorldId.value,
	) {
		if (isInstallingQueuedServerInstalls.value) return false

		if (!serverId || !worldId) {
			handleError(new Error('No server world is available for install.'))
			return false
		}

		const queuedPlans = getStoredServerAddonInstallQueue<InstallableSearchResult>(serverId, worldId)
		if (queuedPlans.size === 0) return true

		if (!parseSshBrowseServerId(serverId)) {
			try {
				await waitForServerContextRuntimeReady(client, serverId)
			} catch (error) {
				handleError(error as Error)
				return false
			}
		}

		isInstallingQueuedServerInstalls.value = true
		queuedInstallProgress.value = {
			completed: 0,
			total: queuedPlans.size,
		}

		try {
			const result = await flushStoredServerAddonInstallQueue({
				serverId,
				worldId,
				install: async (plans) => {
					const addons = await resolveQueuedAddonPlans(plans)
					if (addons.length === 0) return
					const sshId = parseSshBrowseServerId(serverId)
					if (sshId) {
						const installOnSsh = (items: SshInstallItem[]) =>
							runTracked(
								{
									server: { id: sshId, name: sshServerQuery.data.value?.name ?? '' },
									label: formatMessage(messages.installingContent, { count: items.length }),
								},
								(operationId, onProgress) =>
									installSshContent(sshId, items, operationId, (progress) => {
										queuedInstallProgress.value = {
											completed: progress.files_done,
											total: progress.files_total,
										}
										onProgress(progress)
									}),
							)
						try {
							await installOnSsh(addons satisfies SshInstallItem[])
						} catch (error) {
							if (sshErrorCode(error) !== 'ssh_content_duplicate') throw error
							const items = (error as { message?: string }).message?.replace(
								/ looks already installed$/,
								'',
							)
							if (!(await confirmDuplicateInstall(items ?? ''))) return
							await installOnSsh(addons.map((addon) => ({ ...addon, allow_duplicate: true })))
						}
						return
					}
					await client.archon.content_v1.addAddons(serverId, worldId, addons)
				},
				onQueueChange: (plans) => setStoredServerInstallPlans(serverId, worldId, plans),
			})

			if (!result.ok) {
				handleError(result.error as Error)
				return false
			}

			queuedInstallProgress.value = {
				completed: result.flushedPlans.length,
				total: result.flushedPlans.length,
			}
			serverContentProjectIds.value = new Set([
				...serverContentProjectIds.value,
				...result.flushedPlans.map((plan) => plan.projectId),
			])
			if (result.flushedPlans.length > 0) {
				const sshId = parseSshBrowseServerId(serverId)
				await queryClient.invalidateQueries({
					queryKey: sshId ? sshContentKeys.all(sshId) : ['content', 'list', 'v1', serverId],
				})
			}

			return true
		} finally {
			isInstallingQueuedServerInstalls.value = false
			queuedInstallProgress.value = { completed: 0, total: 0 }
		}
	}

	async function discardQueuedServerInstallsAndBack() {
		clearQueuedServerInstalls()
		await router.push(serverBackUrl.value)
	}

	async function installQueuedServerInstallsAndBack() {
		const sid = serverIdQuery.value
		const wid = effectiveServerWorldId.value
		const backUrl = serverBackUrl.value
		const plans = new Map(queuedServerInstalls.value)

		if (sid && wid) {
			writeStoredServerInstallQueue(sid, wid, plans)
		}
		const installed = await flushQueuedServerInstalls(sid, wid)
		if (!installed) return false
		await router.push(backUrl)

		return true
	}

	function getQueuedServerInstallPlans() {
		return queuedServerInstalls.value
	}

	function setQueuedServerInstallPlans(
		plans: Map<string, BrowseInstallPlan<InstallableSearchResult>>,
	) {
		queuedServerInstalls.value = plans
		writeStoredServerInstallQueue(serverIdQuery.value, effectiveServerWorldId.value, plans)
	}

	function onServerFlowBack() {
		serverSetupModalRef.value?.hide()
	}

	async function handleServerModpackFlowCreate(config: CreationFlowContextValue) {
		const sid = serverIdQuery.value
		const wid = effectiveServerWorldId.value
		if (!sid || !wid || (!config.modpackSelection.value && !config.projectInstall.value)) {
			config.loading.value = false
			return
		}

		try {
			if (config.projectInstall.value) {
				await config.installServerContent(sid, wid)
			} else {
				await client.archon.content_v1.installContent(sid, wid, {
					content_variant: 'modpack',
					spec: {
						platform: 'modrinth',
						project_id: config.modpackSelection.value!.projectId,
						version_id: config.modpackSelection.value!.versionId,
					},
					soft_override: false,
					properties: config.buildProperties(),
				} satisfies Archon.Content.v1.InstallWorldContent)
			}

			serverSetupModalRef.value?.hide()
			await router.push(`/hosting/manage/${sid}?openSettings=installation`)
		} catch (err) {
			handleError(err as Error)
			config.loading.value = false
		}
	}

	function markServerProjectInstalled(id: string) {
		serverContentProjectIds.value = new Set([...serverContentProjectIds.value, id])
	}

	return {
		serverIdQuery,
		isSshServer,
		sshServerId,
		worldIdQuery,
		browseFrom,
		serverFlowFrom,
		isFromWorlds,
		isServerContext,
		isSetupServerContext,
		effectiveServerWorldId,
		serverContextServerData,
		serverContextHeaderIcon,
		serverContextPlatform,
		serverContentProjectIds,
		serverInstalledIndex,
		queuedServerInstallRootProjectIds,
		queuedServerInstallProjectIds,
		queuedServerInstallCount,
		selectedServerInstallProjects,
		isInstallingQueuedServerInstalls,
		queuedInstallProgress,
		serverBackUrl,
		serverBackLabel,
		serverBrowseHeading,
		clearQueuedServerInstalls,
		removeQueuedServerInstall,
		flushQueuedServerInstalls,
		discardQueuedServerInstallsAndBack,
		installQueuedServerInstallsAndBack,
		initServerContext,
		watchServerContextChanges,
		getServerProjectVersions,
		getServerUpdateChannel,
		enforceServerSetupRoute,
		getQueuedServerInstallPlans,
		setQueuedServerInstallPlans,
		resolveQueuedServerInstallPlan,
		activeServerModpackInstallProjectId,
		openServerModpackInstallFlow,
		onServerFlowHide,
		onServerFlowBack,
		handleServerModpackFlowCreate,
		markServerProjectInstalled,
	}
}
