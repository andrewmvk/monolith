import { CheckIcon, ClipboardCopyIcon, FolderOpenIcon } from '@modrinth/assets'
import {
	type ButtonMenuOption,
	commonMessages,
	type ConfirmEnvironmentModal,
	type ContentDependencyChain,
	type ContentItem,
	type ContentManagerContext,
	type ContentSide,
	type ContentSourceKind,
	type ContentWarningType,
	defineMessages,
	type DependencyNode,
	type DependencySide,
	enabledForMessages,
	hasDetectedEnvironment,
	isIncompatibleEnvironment,
	isRequiredEnvironment,
	type ManagedContentData,
	resolveDependencyChain,
	resolveSideChain,
	type ShareModal,
	structurallyEqual,
	summarizeManagedContent,
	useVIntl,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, ref, shallowRef, toValue } from 'vue'
import { useRouter } from 'vue-router'

import { useAppSettings } from '@/composables/use-app-settings'
import {
	curseForgeVersionSource,
	curseForgeWebUrl,
	isCurseForgeId,
	projectPagePath,
} from '@/features/curseforge/adapters'
import { isModpackContentItem, usePackContentLabels } from '@/features/modpack-history/pack-content'
import { usePackContentChanges } from '@/features/modpack-history/use-pack-content-changes'
import {
	deleteSshContent,
	setSshContentEnabled,
	setSshContentSides,
} from '@/platform/app-lib/ssh-content/commands'
import type { SshContentItem, SshContentKind } from '@/platform/app-lib/ssh-content/types'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'
import {
	type ContentRelationEntries,
	NO_RELATION_ENTRIES,
} from '@/shared/components/content-relations/types'

import { SSH_BROWSE_WORLD_ID, toSshBrowseServerId } from '../browse-context'
import { describeSshError, isSshConnectionProblem, useSshFailureNotifier } from '../error-messages'
import { contentKindForLoader } from '../installation/platforms'
import { useSshModpackProject } from '../modpack/use-modpack-project'
import { sshServerPath } from '../use-ssh-server-details'
import { buildContentRelations, nameFromFile, toRelationEntries } from './content-relations'
import { requestContentRefresh, sshContentKeys, sshContentQueryOptions } from './queries'
import { useConfirmationModal } from './use-confirmation-modal'
import { useSshContentUpdater } from './use-ssh-content-updater'
import { useSshContentUpload } from './use-ssh-content-upload'

const messages = defineMessages({
	busy: {
		id: 'app.ssh-servers.content.busy',
		defaultMessage: "Another change to this server's content is still running.",
	},
	pluginLock: {
		id: 'app.ssh-servers.content.enabled-for.plugin-lock',
		defaultMessage: 'Plugins can only be enabled for the server.',
	},
	failedToToggle: {
		id: 'app.ssh-servers.content.failed-to-toggle',
		defaultMessage: 'Failed to enable or disable {name}',
	},
	failedToSetEnabledFor: {
		id: 'app.ssh-servers.content.failed-to-set-enabled-for',
		defaultMessage: 'Failed to change where {name} is enabled',
	},
	failedToRemoveContent: {
		id: 'app.ssh-servers.content.failed-to-remove',
		defaultMessage: 'Failed to remove content',
	},
	failedToUpdate: {
		id: 'app.ssh-servers.content.failed-to-update',
		defaultMessage: 'Failed to update content',
	},
	changeSidesTitle: {
		id: 'app.ssh-servers.content.change-sides-title',
		defaultMessage: 'Change where {name} is enabled',
	},

	changeSidesDescription: {
		id: 'app.ssh-servers.content.change-sides-description',
		defaultMessage:
			'Other content needs this where you are turning it off. It is turned off there too, so nothing is left without what it needs.',
	},
	changeSidesOfferDescription: {
		id: 'app.ssh-servers.content.change-sides-offer-description',
		defaultMessage:
			'Nothing else that is enabled there needs the content below any more. You can change it too, or leave it as it is.',
	},
})

/**
 * The content tab of a self-hosted server. It implements the content layout's context over the
 * server's SFTP session, the way the Hosting content tab and the local instance's content page
 * do over theirs. Content is a TanStack query that shows what the server has right away and then
 * enriches it; a change is sent first and the query is loaded again once it settles.
 */
export function useSshContentManager(
	serverId: MaybeRefOrGetter<string>,
	server: MaybeRefOrGetter<SshServer | undefined>,
	options?: { openInstallationSettings?: () => void },
) {
	const { formatMessage } = useVIntl()
	const queryClient = useQueryClient()
	const router = useRouter()
	const appSettings = useAppSettings()

	const environmentModal = ref<InstanceType<typeof ConfirmEnvironmentModal>>()
	const shareModal = ref<InstanceType<typeof ShareModal>>()
	const confirmation = useConfirmationModal()

	const ready = computed(() => !!toValue(server)?.loader && !!toValue(server)?.game_version)
	const loader = computed(() => toValue(server)?.loader ?? '')
	const gameVersion = computed(() => toValue(server)?.game_version ?? '')
	const type = computed(() => contentKindForLoader(toValue(server)?.loader))

	const queryKey = computed(() => sshContentKeys.list(toValue(serverId)))
	const contentQuery = useQuery(
		computed(() => ({
			...sshContentQueryOptions(queryClient, toValue(serverId)),
			enabled: ready.value,
			shallow: true,
		})),
	)

	const operationCount = ref(0)
	const progressByPath = shallowRef<Record<string, number>>({})
	const isBusy = computed(() => operationCount.value > 0)
	const busyMessage = computed(() => (isBusy.value ? formatMessage(messages.busy) : null))

	const notifyFailure = useSshFailureNotifier()

	function environmentSource(item: SshContentItem) {
		return { version: { environment: item.environment } }
	}

	function enabledForWarning(
		item: SshContentItem,
	): { kind: ContentWarningType; tooltip: string } | null {
		if (item.kind !== 'mod') return null
		const source = environmentSource(item)
		if (item.server_enabled && isIncompatibleEnvironment(source, 'server')) {
			return {
				kind: 'environment',
				tooltip: formatMessage(
					item.environment === 'singleplayer_only'
						? enabledForMessages.singleplayerOnlyEnabledForServer
						: enabledForMessages.clientOnlyEnabledForServer,
				),
			}
		}
		if (item.player_enabled && isIncompatibleEnvironment(source, 'player')) {
			return {
				kind: 'server-only',
				tooltip: formatMessage(enabledForMessages.serverOnlyEnabledForPlayers),
			}
		}
		if (!hasDetectedEnvironment(source)) {
			return {
				kind: 'unknown-environment',
				tooltip: formatMessage(enabledForMessages.unknownEnvironment),
			}
		}
		return null
	}

	/** The side a kind of content cannot be enabled for: plugins never go to players. */
	function lockedSideOf(kind: SshContentKind): ContentSide | null {
		if (kind === 'plugin') return 'player'
		return kind === 'resourcepack' || kind === 'shader' ? 'server' : null
	}

	function lockMessageOf(kind: SshContentKind) {
		return kind === 'resourcepack'
			? enabledForMessages.resourcePackLock
			: kind === 'shader'
				? enabledForMessages.shaderLock
				: messages.pluginLock
	}

	function embeddedIconOf(item: SshContentItem) {
		const source = item.embedded_icon
		if (!source) return undefined
		return {
			queryKey: [
				'ssh-server-content',
				'embedded-icon',
				toValue(serverId),
				item.path,
				item.modified,
				item.size,
			] as const,
			queryFn: () => fetch(source).then((response) => response.blob()),
		}
	}

	const packSourceKind = computed<ContentSourceKind>(() =>
		toValue(server)?.modpack?.source === 'modrinth' ? 'modrinth_modpack' : 'imported_modpack',
	)

	function toContentItem(item: SshContentItem): ContentItem {
		const project = item.project
		const progress = progressByPath.value[item.path]
		const warning = enabledForWarning(item)
		const lockedSide = lockedSideOf(item.kind)
		const disabledSides: ContentSide[] = lockedSide ? [lockedSide] : []
		return {
			project: {
				id: project?.id ?? item.path,
				slug: project?.slug ?? project?.id ?? item.path,
				title: project?.title ?? item.embedded_name ?? nameFromFile(item.file_name),
				icon_url: project?.icon_url ?? undefined,
				license: project?.license,
				categories: project?.categories,
				additional_categories: project?.additional_categories,
			},
			version: {
				id: item.version?.id ?? item.path,
				version_number:
					item.version?.version_number ??
					item.embedded_version ??
					formatMessage(commonMessages.unknownLabel),
				file_name: item.file_name,
				date_published: item.version?.date_published ?? undefined,
			},
			owner: item.owner
				? {
						id: item.owner.id,
						name: item.owner.name,
						type: item.owner.type,
						avatar_url: item.owner.avatar_url ?? undefined,
					}
				: undefined,
			id: item.path,
			external: !project,
			enabled: item.enabled,
			enabledFor: {
				server: item.server_enabled,
				player: item.player_enabled,
				locked: lockedSide !== null,
				lockedTooltip: lockedSide ? formatMessage(lockMessageOf(item.kind)) : undefined,
				disabledSides,
				warningTooltip: warning?.tooltip,
				warningKind: warning?.kind,
			},
			file_name: item.file_name,
			file_path: item.path,
			size: item.size,
			date_added: new Date(item.modified * 1000).toISOString(),
			project_type: item.kind,
			has_update: item.has_update && !item.from_modpack,
			update_version_id: item.update_version_id,
			environment: item.environment ?? undefined,
			installing: progress !== undefined,
			installProgress: progress,
			embeddedIcon: embeddedIconOf(item),
			source_kind: item.from_modpack ? packSourceKind.value : undefined,
		}
	}

	const allItems = computed(() => contentQuery.data.value?.items ?? [])
	const linkedModpack = computed(() => toValue(server)?.modpack ?? null)
	const modpackItems = computed(() =>
		linkedModpack.value ? allItems.value.filter((item) => item.from_modpack) : [],
	)
	const contentItems = computed<ContentItem[]>(() => allItems.value.map(toContentItem))
	const itemsByPath = computed(() => new Map(allItems.value.map((item) => [item.path, item])))
	const relations = computed(() => buildContentRelations(allItems.value))

	let previousRelationEntries = new Map<string, ContentRelationEntries>()

	/** What each row is linked to, ready for the pills in the table. Rows without links are absent. */
	const relationEntries = computed(() => {
		const entries = new Map<string, ContentRelationEntries>()
		for (const [path, linked] of relations.value) {
			if (linked.requiredBy.length === 0 && linked.requires.length === 0) continue
			entries.set(path, {
				requiredBy: toRelationEntries(linked.requiredBy),
				requires: toRelationEntries(linked.requires),
			})
		}
		for (const [path, found] of entries) {
			const before = previousRelationEntries.get(path)
			if (before && structurallyEqual(before, found)) entries.set(path, before)
		}
		previousRelationEntries = entries
		return entries
	})

	function relationEntriesOf(path: string) {
		return relationEntries.value.get(path) ?? NO_RELATION_ENTRIES
	}

	const modpackProject = useSshModpackProject(server)
	const packChanges = usePackContentChanges(() =>
		linkedModpack.value ? { kind: 'ssh_server', id: toValue(serverId) } : null,
	)
	const packLabels = usePackContentLabels(() => {
		const linked = linkedModpack.value
		if (!linked) return null
		const project = modpackProject.data.value
		return {
			id: linked.project_id ?? linked.name,
			slug: project?.slug ?? linked.project_id ?? linked.name,
			name: project?.title ?? linked.name,
			iconUrl: project?.icon_url ?? undefined,
		}
	})
	const managedContent = computed<ManagedContentData | null>(() => {
		const linked = linkedModpack.value
		if (!linked) return null
		const project = modpackProject.data.value
		const slug = project?.slug ?? linked.project_id
		return {
			card: {
				kind: 'modpack',
				manager: {
					name: project?.title ?? linked.name,
					iconUrl: project?.icon_url ?? undefined,
					link: slug ? projectPagePath(linked.project_id ?? slug, slug) : undefined,
				},
				summary: summarizeManagedContent(modpackItems.value.map(toContentItem)),
				versionNumber: linked.version_number ?? undefined,
				versionLink:
					slug && linked.version_id ? `/project/${slug}/version/${linked.version_id}` : undefined,
				canSwitchVersion: linked.source !== 'file',
			},
		}
	})

	function packChangesOf(path: string) {
		const raw = itemsByPath.value.get(path)
		return raw?.from_modpack ? packChanges.changesOf(raw.project_id, raw.path) : []
	}

	const error = computed<Error | null>(() => {
		const failure = contentQuery.error.value
		if (!failure || isSshConnectionProblem(failure)) return null
		return new Error(describeSshError(failure, formatMessage))
	})

	function reload() {
		if (linkedModpack.value) packChanges.refreshSoon()
		return queryClient.invalidateQueries({ queryKey: queryKey.value, exact: true })
	}

	/**
	 * Sends a change and reads back what the server ends up with, which also puts things right when
	 * the change failed. The table shows the result once it is loaded.
	 */
	async function change(send: () => Promise<void>, failureTitle: string) {
		await runOperation(async () => {
			try {
				await send()
			} catch (failure) {
				notifyFailure(failureTitle, failure)
			}
			await reload()
		})
	}

	async function setEnabled(items: ContentItem[], enabled: boolean) {
		const paths = items.map((item) => item.id)
		if (paths.length === 0) return
		const name = items[0].project.title
		await change(
			() => setSshContentEnabled(toValue(serverId), paths, enabled),
			formatMessage(messages.failedToToggle, { name }),
		)
	}

	async function toggleEnabled(item: ContentItem) {
		await setEnabled([item], !item.enabled)
	}

	async function setEnabledFor(item: ContentItem, side: ContentSide, enabled: boolean) {
		const raw = itemsByPath.value.get(item.id)
		if (!raw || isBusy.value || side === lockedSideOf(raw.kind)) return
		if (raw.kind === 'mod' && !appSettings.skipNonEssentialWarnings) {
			const source = environmentSource(raw)
			const needsConfirmation = enabled
				? isIncompatibleEnvironment(source, side)
				: isRequiredEnvironment(source, side)
			if (needsConfirmation) {
				const confirmed = await environmentModal.value?.show(
					item.project.title,
					side,
					enabled,
					raw.environment === 'singleplayer_only',
				)
				if (!confirmed) return
			}
		}
		const alsoLeaving: SshContentItem[] = []
		const losesSide =
			!enabled && raw.enabled && (side === 'server' ? raw.server_enabled : raw.player_enabled)
		if (losesSide && !appSettings.skipNonEssentialWarnings) {
			const chain = sideChainOf(raw, side)
			if (chain.dependents.length > 0 || chain.orphans.length > 0) {
				const confirmed = await confirmation.ask({
					title: formatMessage(messages.changeSidesTitle, { name: item.project.title }),
					description: formatMessage(
						chain.dependents.length > 0
							? messages.changeSidesDescription
							: messages.changeSidesOfferDescription,
					),
					proceedLabel: formatMessage(commonMessages.confirmButton),
					proceedIcon: CheckIcon,
					danger: false,
					requiredBy: toRelationEntries(chain.dependents),
					offered: toRelationEntries(chain.orphans),
				})
				if (!confirmed) return
				alsoLeaving.push(...chain.dependents)
				if (confirmation.includeOffered.value) alsoLeaving.push(...chain.orphans)
			}
		}
		const changes = groupSideChanges([raw, ...alsoLeaving], side, enabled)
		await change(
			async () => {
				for (const { server, player, paths } of changes) {
					await setSshContentSides(toValue(serverId), paths, server, player)
				}
			},
			formatMessage(messages.failedToSetEnabledFor, { name: item.project.title }),
		)
	}

	/**
	 * What has to follow when `item` stops running on `side`: the content that needs it there, and
	 * the content that nothing running there needs once it and those are gone.
	 */
	function sideChainOf(item: SshContentItem, side: DependencySide) {
		const nodes = allItems.value.map((candidate) => ({
			id: candidate.path,
			enabled: candidate.enabled,
			sides: { server: candidate.server_enabled, player: candidate.player_enabled },
			changeable: lockedSideOf(candidate.kind) !== side,
			requires: (relations.value.get(candidate.path)?.requires ?? []).map((target) => target.path),
		}))
		const chain = resolveSideChain(nodes, [item.path], side)
		const resolve = (paths: string[]) =>
			paths.flatMap((path) => {
				const found = itemsByPath.value.get(path)
				return found ? [found] : []
			})
		return { dependents: resolve(chain.dependents), orphans: resolve(chain.orphans) }
	}

	/**
	 * The items grouped by the sides they end up with after `side` is set to `enabled` on each, since
	 * the other side of each item is kept and one call sets the same sides for all its paths.
	 */
	function groupSideChanges(items: SshContentItem[], side: DependencySide, enabled: boolean) {
		const groups = new Map<string, { server: boolean; player: boolean; paths: string[] }>()
		for (const target of items) {
			const server = side === 'server' ? enabled : target.server_enabled
			const player = side === 'player' ? enabled : target.player_enabled
			const key = `${server}:${player}`
			const group = groups.get(key)
			if (group) group.paths.push(target.path)
			else groups.set(key, { server, player, paths: [target.path] })
		}
		return [...groups.values()]
	}

	async function deleteItems(items: ContentItem[]) {
		const paths = items.map((item) => item.id)
		if (paths.length === 0) return
		await change(
			() => deleteSshContent(toValue(serverId), paths),
			formatMessage(messages.failedToRemoveContent),
		)
	}

	/**
	 * The content that has to follow when `items` are switched off or removed: what needs them, and
	 * what only they needed, from the links recorded when the content was installed.
	 */
	function getDependencyChain(
		items: ContentItem[],
		action: 'disable' | 'remove',
	): ContentDependencyChain | null {
		if (appSettings.skipNonEssentialWarnings) return null
		const nodes: DependencyNode[] = allItems.value.map((item) => ({
			id: item.path,
			enabled: item.enabled,
			requires: (relations.value.get(item.path)?.requires ?? []).map((target) => target.path),
		}))
		const chain = resolveDependencyChain(
			nodes,
			items.map((item) => item.id),
			action,
		)
		const itemsById = new Map(contentItems.value.map((item) => [item.id, item]))
		const resolve = (ids: string[]) =>
			ids.flatMap((id) => {
				const item = itemsById.get(id)
				return item ? [item] : []
			})
		const dependents = resolve(chain.dependents)
		const orphans = resolve(chain.orphans)
		return dependents.length > 0 || orphans.length > 0 ? { dependents, orphans } : null
	}

	async function runOperation<T>(run: (operationId: string) => Promise<T>) {
		operationCount.value += 1
		try {
			return await run(crypto.randomUUID())
		} finally {
			operationCount.value -= 1
		}
	}

	const updater = useSshContentUpdater({
		serverId,
		items: contentItems,
		isBusy,
		progressByPath,
		runOperation,
		reload,
		failureTitle: () => formatMessage(messages.failedToUpdate),
	})

	function browse() {
		void router.push({
			path: `/browse/${type.value}`,
			query: { sid: toSshBrowseServerId(toValue(serverId)), wid: SSH_BROWSE_WORLD_ID },
		})
	}

	const upload = useSshContentUpload({ serverId, type, runOperation, reload })

	async function shareItems(
		items: ContentItem[],
		format: 'names' | 'file-names' | 'urls' | 'markdown',
	) {
		const source = items.length > 0 ? items : contentItems.value
		const nameOf = (item: ContentItem) => item.project.title ?? item.file_name
		const linked = source.filter((item) => !item.external)
		const lines: Record<typeof format, string[]> = {
			names: source.map(nameOf),
			'file-names': source.map((item) => item.file_name),
			urls: linked.map(projectWebUrl),
			markdown: source.map((item) =>
				item.external ? nameOf(item) : `[${nameOf(item)}](${projectWebUrl(item)})`,
			),
		}
		await shareModal.value?.show(lines[format].join('\n'))
	}

	function projectWebUrl(item: ContentItem) {
		return isCurseForgeId(item.project.id)
			? curseForgeWebUrl(item.project.slug ?? item.project.id, item.project_type)
			: `https://modrinth.com/${item.project_type}/${item.project.slug}`
	}

	function getOverflowOptions(item: ContentItem): ButtonMenuOption[] {
		const options: ButtonMenuOption[] = [
			{
				id: 'show-file',
				label: formatMessage(commonMessages.showFileButton),
				icon: FolderOpenIcon,
				action: () => {
					const folder = (item.file_path ?? '').split('/').slice(0, -1).join('/')
					void router.push({
						path: `${sshServerPath(toValue(serverId))}/files`,
						query: { path: `/${folder}` },
					})
				},
			},
		]
		if (!item.external) {
			options.push({
				id: 'copy-link',
				label: formatMessage(commonMessages.copyLinkButton),
				icon: ClipboardCopyIcon,
				action: async () => {
					await navigator.clipboard.writeText(projectWebUrl(item))
				},
			})
		}
		return options
	}

	function mapToTableItem(item: ContentItem) {
		const hasProject = !item.external
		const slugOrId = item.project.slug ?? item.project.id
		const fromCurseForge = isCurseForgeId(item.project.id)
		return {
			id: item.id,
			project: item.project,
			projectLink: hasProject ? projectPagePath(item.project.id, slugOrId) : undefined,
			version: item.version,
			versionLink:
				hasProject && item.version?.id && !fromCurseForge
					? `/project/${slugOrId}/version/${item.version.id}`
					: undefined,
			owner: item.owner
				? { ...item.owner, link: item.owner.link ?? `/user/${encodeURIComponent(item.owner.id)}` }
				: undefined,
			external: item.external ?? !hasProject,
			enabled: item.enabled,
			enabledFor: item.enabledFor,
			installing: item.installing,
			installProgress: item.installProgress,
			hasUpdate: item.has_update,
			embeddedIcon: item.embeddedIcon,
			hideSwitchVersion: isModpackContentItem(item) || undefined,
			source: item.source_kind ? packLabels.source.value : undefined,
		}
	}

	const context: ContentManagerContext = {
		items: contentItems,
		loading: computed(() => contentQuery.isLoading.value),
		error,
		managedContent,
		isPackLocked: ref(false),
		openManagedContentSettings: options?.openInstallationSettings,
		isBusy,
		busyMessage,
		disableWhileMutating: false,
		skipNonEssentialWarnings: computed(() => appSettings.skipNonEssentialWarnings),
		contentTypeLabel: type,
		currentGameVersion: gameVersion,
		currentLoader: loader,
		toggleEnabled,
		setEnabledFor,
		deleteItem: (item) => deleteItems([item]),
		bulkDeleteItems: deleteItems,
		bulkEnableItems: (items) => setEnabled(items, true),
		bulkDisableItems: (items) => setEnabled(items, false),
		getDependencyChain,
		refresh: async () => {
			requestContentRefresh(toValue(serverId))
			await contentQuery.refetch()
		},
		browse,
		uploadFiles: upload.uploadFiles,
		hasUpdateSupport: true,
		versionSource: curseForgeVersionSource,
		updateItem: updater.updateItem,
		bulkUpdateSelections: updater.bulkUpdate,
		bulkUpdatesInBackground: true,
		switchVersion: updater.switchVersion,
		getOverflowOptions,
		shareItems: (items, format) => void shareItems(items, format),
		deletionContext: 'server',
		showEnvironmentWarnings: true,
		getItemId: (item) => item.id,
		mapToTableItem,
		filterPersistKey: `ssh-server:${toValue(serverId)}`,
		showModpackContentFilter: computed(() => !!linkedModpack.value),
		contentListHeading: packLabels.heading,
	}

	return {
		context,
		contentQuery,
		ready,
		environmentModal,
		confirmModal: confirmation.modal,
		confirmationContent: confirmation.content,
		includeOfferedContent: confirmation.includeOffered,
		shareModal,
		acceptConfirmation: confirmation.accept,
		hideConfirmation: confirmation.hide,
		relationEntriesOf,
		...upload,
		...updater,
		currentGameVersion: gameVersion,
		currentLoader: loader,
		isBusy,
		busyMessage,
		reload,
		managedContent,
		packChangesOf,
	}
}
