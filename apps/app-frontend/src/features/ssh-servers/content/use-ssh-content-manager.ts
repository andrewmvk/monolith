import type { Labrinth } from '@modrinth/api-client'
import {
	CheckIcon,
	ClipboardCopyIcon,
	FolderOpenIcon,
	SlashIcon,
	TrashIcon,
} from '@modrinth/assets'
import {
	type ButtonMenuOption,
	commonMessages,
	type ConfirmEnvironmentModal,
	type ContentItem,
	type ContentManagerContext,
	type ContentSide,
	type ContentUpdaterModal,
	type ContentWarningType,
	defineMessages,
	formatContentTypeSentence,
	hasDetectedEnvironment,
	injectModrinthClient,
	injectNotificationManager,
	isIncompatibleEnvironment,
	isRequiredEnvironment,
	type ManagedContentData,
	type ManagedContentModal,
	type ShareModal,
	summarizeManagedContent,
	type UnknownFileWarningModal,
	type UpdateAllSelection,
	useVIntl,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, nextTick, ref, shallowRef, toValue } from 'vue'
import { useRouter } from 'vue-router'

import { useAppSettings } from '@/composables/use-app-settings'
import {
	curseForgeVersionSource,
	curseForgeWebUrl,
	isCurseForgeId,
	projectPagePath,
} from '@/features/curseforge/adapters'
import { is_file_on_modrinth } from '@/helpers/instance'
import { get as getSettings, set as setSettings } from '@/helpers/settings'
import {
	addSshContentFiles,
	deleteSshContent,
	setSshContentEnabled,
	setSshContentSides,
	updateSshContent,
} from '@/platform/app-lib/ssh-content/commands'
import type {
	SshContent,
	SshContentItem,
	SshContentKind,
	SshUpdateItem,
} from '@/platform/app-lib/ssh-content/types'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'
import { pickLocalPaths } from '@/platform/native-paths'

import { SSH_BROWSE_WORLD_ID, toSshBrowseServerId } from '../browse-context'
import { describeSshError, isSshConnectionProblem, useSshFailureNotifier } from '../error-messages'
import { useSshModpackProject } from '../modpack/use-modpack-project'
import { sshServerPath } from '../use-ssh-server-details'
import {
	affectedDependents,
	buildContentRelations,
	type ContentRelationEntries,
	type ContentSideLoss,
	lossOfAllSides,
	nameFromFile,
	NO_RELATION_ENTRIES,
	toRelationEntries,
} from './content-relations'
import { memoizePerItem } from './item-memo'
import { sshContentKeys, sshContentQueryOptions } from './queries'
import { useConfirmationModal } from './use-confirmation-modal'
import { useEmbeddedIconUrls } from './use-embedded-icon-urls'

const messages = defineMessages({
	busy: {
		id: 'app.ssh-servers.content.busy',
		defaultMessage: "Another change to this server's content is still running.",
	},
	pluginLock: {
		id: 'app.ssh-servers.content.enabled-for.plugin-lock',
		defaultMessage: 'Plugins can only be enabled for the server.',
	},
	resourcePackLock: {
		id: 'app.ssh-servers.content.enabled-for.resource-pack-lock',
		defaultMessage: 'Resource packs can only be enabled for players.',
	},
	shaderLock: {
		id: 'app.ssh-servers.content.enabled-for.shader-lock',
		defaultMessage: 'Shaders can only be enabled for players.',
	},
	unknownEnvironment: {
		id: 'app.ssh-servers.content.enabled-for.compatibility-unknown-warning',
		defaultMessage:
			"We couldn't determine whether this content works on the server, for players, or both.",
	},
	clientOnlyEnabledForServer: {
		id: 'app.ssh-servers.content.enabled-for.client-only-on-server-warning',
		defaultMessage:
			'This client-only content is enabled on the server and may prevent the server from starting.',
	},
	singleplayerOnlyEnabledForServer: {
		id: 'app.ssh-servers.content.enabled-for.singleplayer-only-on-server-warning',
		defaultMessage:
			'This singleplayer-only content is enabled on the server and may prevent the server from starting.',
	},
	serverOnlyEnabledForPlayers: {
		id: 'app.ssh-servers.content.enabled-for.server-only-for-players-warning',
		defaultMessage:
			'This server-only content is included for players and may cause issues when they launch the game.',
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
	failedToUpload: {
		id: 'app.ssh-servers.content.failed-to-upload',
		defaultMessage: 'Failed to upload file',
	},
	uploadedTitle: {
		id: 'app.ssh-servers.content.uploaded-title',
		defaultMessage: 'Successfully uploaded',
	},
	uploadedOne: {
		id: 'app.ssh-servers.content.uploaded-one',
		defaultMessage: '"{name}" was added',
	},
	uploadedMany: {
		id: 'app.ssh-servers.content.uploaded-many',
		defaultMessage: '{count} projects were added',
	},
	deleteTitle: {
		id: 'app.ssh-servers.content.delete-title',
		defaultMessage: 'Delete {itemType}',
	},
	deleteDescription: {
		id: 'app.ssh-servers.content.delete-description',
		defaultMessage:
			'Deleting content can permanently affect your world and may cause missing content or unexpected issues when the server loads again.',
	},
	deleteButton: {
		id: 'app.ssh-servers.content.delete-button',
		defaultMessage: 'Delete {count, number} {itemType}',
	},
	disableTitle: {
		id: 'app.ssh-servers.content.disable-title',
		defaultMessage: 'Disable {itemType}',
	},
	disableDescription: {
		id: 'app.ssh-servers.content.disable-description',
		defaultMessage:
			'Disabling content that other enabled content needs can stop that content from working or prevent the server from starting.',
	},
	changeSidesTitle: {
		id: 'app.ssh-servers.content.change-sides-title',
		defaultMessage: 'Change where {name} is enabled',
	},
	changeSidesDescription: {
		id: 'app.ssh-servers.content.change-sides-description',
		defaultMessage:
			'Other content that needs this is still enabled where you are turning it off, and may stop working or prevent the server from starting.',
	},
})

/** The kind of content the browse and upload actions work with, by the loader the server runs. */
function contentKindForLoader(loader: string | null | undefined): SshContentKind {
	switch (loader?.toLowerCase()) {
		case 'paper':
		case 'purpur':
		case 'spigot':
		case 'bukkit':
			return 'plugin'
		case 'vanilla':
			return 'datapack'
		default:
			return 'mod'
	}
}

function sortVersionsByPublishedDate(versions: Labrinth.Versions.v2.Version[]) {
	return [...versions].sort(
		(a, b) => new Date(b.date_published).getTime() - new Date(a.date_published).getTime(),
	)
}

/**
 * The content tab of a self-hosted server. It implements the content layout's context over the
 * server's SFTP session, the way the Hosting content tab and the local instance's content page
 * do over theirs. Content is a TanStack query that shows what the server has right away and then
 * enriches it; changes are applied to the query data first and sent after, and the query is
 * loaded again once they settle.
 */
export function useSshContentManager(
	serverId: MaybeRefOrGetter<string>,
	server: MaybeRefOrGetter<SshServer | undefined>,
	options?: { openInstallationSettings?: () => void },
) {
	const { formatMessage, locale } = useVIntl()
	const { addNotification, handleError } = injectNotificationManager()
	const queryClient = useQueryClient()
	const client = injectModrinthClient()
	const router = useRouter()
	const appSettings = useAppSettings()

	const environmentModal = ref<InstanceType<typeof ConfirmEnvironmentModal>>()
	const shareModal = ref<InstanceType<typeof ShareModal>>()
	const unknownFileModal = ref<InstanceType<typeof UnknownFileWarningModal>>()
	const updaterModal = ref<InstanceType<typeof ContentUpdaterModal>>()
	const unknownFileName = ref('')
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
						? messages.singleplayerOnlyEnabledForServer
						: messages.clientOnlyEnabledForServer,
				),
			}
		}
		if (item.player_enabled && isIncompatibleEnvironment(source, 'player')) {
			return { kind: 'server-only', tooltip: formatMessage(messages.serverOnlyEnabledForPlayers) }
		}
		if (!hasDetectedEnvironment(source)) {
			return { kind: 'unknown-environment', tooltip: formatMessage(messages.unknownEnvironment) }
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
			? messages.resourcePackLock
			: kind === 'shader'
				? messages.shaderLock
				: messages.pluginLock
	}

	const embeddedIcons = useEmbeddedIconUrls()

	function buildContentItem(item: SshContentItem): ContentItem {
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
				icon_url: project?.icon_url ?? embeddedIcons.urlOf(item),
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
			has_update: item.has_update,
			update_version_id: item.update_version_id,
			environment: item.environment ?? undefined,
			installing: progress !== undefined,
			installProgress: progress,
		}
	}

	const contentItemMemo = memoizePerItem(
		buildContentItem,
		(item) => `${locale.value}:${progressByPath.value[item.path] ?? ''}`,
	)
	const toContentItem = contentItemMemo.get

	const allItems = computed(() => contentQuery.data.value?.items ?? [])
	const linkedModpack = computed(() => toValue(server)?.modpack ?? null)
	const modpackItems = computed(() =>
		linkedModpack.value ? allItems.value.filter((item) => item.from_modpack) : [],
	)
	const rawItems = computed(() =>
		linkedModpack.value ? allItems.value.filter((item) => !item.from_modpack) : allItems.value,
	)
	const contentItems = computed<ContentItem[]>(() => {
		embeddedIcons.keepOnly(new Set(allItems.value.map((item) => item.path)))
		return rawItems.value.map(toContentItem)
	})
	const itemsByPath = computed(() => new Map(allItems.value.map((item) => [item.path, item])))
	const relations = computed(() => buildContentRelations(allItems.value))

	/** The paths of the rows the content table lists. */
	const listedPaths = computed(() => new Set(rawItems.value.map((item) => item.path)))

	/** What each row is linked to, ready for the pills in the table. Rows without links are absent. */
	const relationEntries = computed(() => {
		const listed = listedPaths.value
		const entries = new Map<string, ContentRelationEntries>()
		for (const [path, linked] of relations.value) {
			if (linked.requiredBy.length === 0 && linked.requires.length === 0) continue
			entries.set(path, {
				requiredBy: toRelationEntries(linked.requiredBy, listed),
				requires: toRelationEntries(linked.requires, listed),
			})
		}
		return entries
	})

	function relationEntriesOf(path: string) {
		return relationEntries.value.get(path) ?? NO_RELATION_ENTRIES
	}

	function lossesOf(items: ContentItem[]): ContentSideLoss[] {
		return items.flatMap((item) => {
			const raw = itemsByPath.value.get(item.id)
			return raw ? [lossOfAllSides(raw)] : []
		})
	}

	function dependentEntries(losses: ContentSideLoss[]) {
		return toRelationEntries(affectedDependents(relations.value, losses), listedPaths.value)
	}

	const modpackProject = useSshModpackProject(server)
	const modpackContentModal = ref<InstanceType<typeof ManagedContentModal>>()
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

	function viewManagedContent() {
		modpackContentModal.value?.show(modpackItems.value.map(toContentItem))
	}

	const error = computed<Error | null>(() => {
		const failure = contentQuery.error.value
		if (!failure || isSshConnectionProblem(failure)) return null
		return new Error(describeSshError(failure, formatMessage))
	})

	function patchPaths(paths: string[], patch: (item: SshContentItem) => SshContentItem) {
		const targets = new Set(paths)
		return (items: SshContentItem[]) =>
			items.map((item) => (targets.has(item.path) ? patch(item) : item))
	}

	function reload() {
		return queryClient.invalidateQueries({ queryKey: queryKey.value, exact: true })
	}

	/**
	 * Applies a change to the cached content first, so the table answers at once, then sends it.
	 * Whatever the server ends up with is read back afterwards, which also puts things right when
	 * the change failed.
	 */
	async function change(
		update: (items: SshContentItem[]) => SshContentItem[],
		send: () => Promise<void>,
		failureTitle: string,
	) {
		await queryClient.cancelQueries({ queryKey: queryKey.value, exact: true })
		queryClient.setQueryData<SshContent>(queryKey.value, (data) =>
			data ? { ...data, items: update(data.items) } : data,
		)
		try {
			await send()
		} catch (failure) {
			notifyFailure(failureTitle, failure)
		} finally {
			void reload()
		}
	}

	function withSides(item: SshContentItem, server: boolean, player: boolean): SshContentItem {
		if (!server && !player) {
			return {
				...item,
				enabled: false,
				server_enabled: false,
				player_enabled: false,
				side_locked: true,
			}
		}
		return {
			...item,
			side: server && player ? 'both' : server ? 'server' : 'client',
			enabled: true,
			server_enabled: server,
			player_enabled: player,
			side_locked: true,
		}
	}

	function withEnabled(item: SshContentItem, enabled: boolean): SshContentItem {
		return {
			...item,
			enabled,
			server_enabled: enabled && item.side !== 'client',
			player_enabled: enabled && item.side !== 'server',
		}
	}

	async function setEnabled(items: ContentItem[], enabled: boolean) {
		const paths = items.map((item) => item.id)
		if (paths.length === 0) return
		const name = items[0].project.title
		await change(
			patchPaths(paths, (item) => withEnabled(item, enabled)),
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
		const server = side === 'server' ? enabled : raw.server_enabled
		const player = side === 'player' ? enabled : raw.player_enabled
		const losesSide = !enabled && (side === 'server' ? raw.server_enabled : raw.player_enabled)
		if (losesSide && !appSettings.skipNonEssentialWarnings) {
			const requiredBy = dependentEntries([
				{ item: raw, server: side === 'server', player: side === 'player' },
			])
			if (requiredBy.length > 0) {
				const confirmed = await confirmation.ask({
					title: formatMessage(messages.changeSidesTitle, { name: item.project.title }),
					description: formatMessage(messages.changeSidesDescription),
					proceedLabel: formatMessage(commonMessages.confirmButton),
					proceedIcon: CheckIcon,
					danger: false,
					requiredBy,
				})
				if (!confirmed) return
			}
		}
		await change(
			patchPaths([item.id], (current) => withSides(current, server, player)),
			() => setSshContentSides(toValue(serverId), [item.id], server, player),
			formatMessage(messages.failedToSetEnabledFor, { name: item.project.title }),
		)
	}

	async function deleteItems(items: ContentItem[]) {
		const paths = items.map((item) => item.id)
		if (paths.length === 0) return
		const removed = new Set(paths)
		await change(
			(current) => current.filter((item) => !removed.has(item.path)),
			() => deleteSshContent(toValue(serverId), paths),
			formatMessage(messages.failedToRemoveContent),
		)
	}

	function confirmDeleteItems(items: ContentItem[]) {
		if (appSettings.skipNonEssentialWarnings) return Promise.resolve(true)
		const itemType = formatContentTypeSentence(formatMessage, type.value, items.length)
		return confirmation.ask({
			title: formatMessage(messages.deleteTitle, { itemType }),
			description: formatMessage(messages.deleteDescription),
			proceedLabel: formatMessage(messages.deleteButton, { count: items.length, itemType }),
			proceedIcon: TrashIcon,
			danger: true,
			requiredBy: dependentEntries(lossesOf(items)),
		})
	}

	/** Disabling asks first only when enabled content that needs what is switched off would be left behind. */
	async function confirmAction(action: 'enable' | 'disable', items: ContentItem[]) {
		if (action === 'enable' || appSettings.skipNonEssentialWarnings) return true
		const requiredBy = dependentEntries(lossesOf(items))
		if (requiredBy.length === 0) return true
		return confirmation.ask({
			title: formatMessage(messages.disableTitle, {
				itemType: formatContentTypeSentence(formatMessage, type.value, items.length),
			}),
			description: formatMessage(messages.disableDescription),
			proceedLabel: formatMessage(commonMessages.disableButton),
			proceedIcon: SlashIcon,
			danger: false,
			requiredBy,
		})
	}

	async function runOperation<T>(run: (operationId: string) => Promise<T>) {
		operationCount.value += 1
		try {
			return await run(crypto.randomUUID())
		} finally {
			operationCount.value -= 1
		}
	}

	const updatingProject = ref<ContentItem | null>(null)
	const loadingChangelog = ref(false)
	const updatingProjectId = computed(() => {
		const item = updatingProject.value
		return item && !item.external ? item.project.id : null
	})
	const projectVersionsQuery = useQuery({
		queryKey: computed(() => ['labrinth', 'versions', 'v2', updatingProjectId.value]),
		queryFn: () =>
			isCurseForgeId(updatingProjectId.value)
				? curseForgeVersionSource.getProjectVersions(updatingProjectId.value!)
				: client.labrinth.versions_v2.getProjectVersions(updatingProjectId.value!, {
						include_changelog: false,
					}),
		enabled: computed(() => !!updatingProjectId.value),
	})
	const updatingProjectVersions = computed(() =>
		sortVersionsByPublishedDate(projectVersionsQuery.data.value ?? []),
	)

	function resetUpdateState() {
		updatingProject.value = null
		loadingChangelog.value = false
	}

	async function runUpdate(updates: SshUpdateItem[], onProgress?: (completed: number) => void) {
		if (updates.length === 0) return
		const paths = updates.map((update) => update.path)
		progressByPath.value = {
			...progressByPath.value,
			...Object.fromEntries(paths.map((path) => [path, 0])),
		}
		try {
			await runOperation((operationId) =>
				updateSshContent(toValue(serverId), updates, operationId, (progress) => {
					onProgress?.(progress.files_done)
					const percent =
						progress.bytes_total > 0 ? (progress.bytes_done / progress.bytes_total) * 100 : 0
					progressByPath.value = {
						...progressByPath.value,
						...Object.fromEntries(paths.map((path) => [path, percent])),
					}
				}),
			)
		} catch (failure) {
			notifyFailure(formatMessage(messages.failedToUpdate), failure)
			throw failure
		} finally {
			progressByPath.value = Object.fromEntries(
				Object.entries(progressByPath.value).filter(([path]) => !paths.includes(path)),
			)
			void reload()
		}
	}

	async function updateItem(id: string) {
		const item = contentItems.value.find((candidate) => candidate.id === id)
		if (!item?.has_update || item.external) return
		updatingProject.value = item
		loadingChangelog.value = false
		await nextTick()
		updaterModal.value?.show(item.update_version_id ?? undefined)
	}

	async function switchVersion(item: ContentItem) {
		if (item.external || !item.version?.id) return
		updatingProject.value = item
		loadingChangelog.value = false
		await nextTick()
		updaterModal.value?.show(item.version.id, { switchMode: true })
	}

	async function handleModalUpdate(selectedVersion: Labrinth.Versions.v2.Version) {
		const item = updatingProject.value
		if (!item || isBusy.value) return
		try {
			await runUpdate([{ path: item.id, version_id: selectedVersion.id }])
		} catch {
			return
		} finally {
			resetUpdateState()
		}
	}

	async function bulkUpdate(
		selections: UpdateAllSelection[],
		onProgress?: (completed: number) => void,
	) {
		if (isBusy.value) return
		const updates = selections.flatMap((selection) => {
			const item = contentItems.value.find((candidate) => candidate.id === selection.id)
			if (!item?.has_update || item.external || item.installing) return []
			return [{ path: item.id, version_id: selection.version.id }]
		})
		await runUpdate(updates, onProgress)
	}

	function spliceVersionInCache(fullVersion: Labrinth.Versions.v2.Version) {
		const projectId = updatingProjectId.value
		if (!projectId) return
		queryClient.setQueryData(
			['labrinth', 'versions', 'v2', projectId],
			(old: Labrinth.Versions.v2.Version[] | undefined) =>
				old?.map((version) => (version.id === fullVersion.id ? fullVersion : version)),
		)
	}

	async function handleVersionSelect(version: Labrinth.Versions.v2.Version) {
		if (version.changelog || isCurseForgeId(version.id)) return
		loadingChangelog.value = true
		try {
			spliceVersionInCache(await client.labrinth.versions_v2.getVersion(version.id))
		} catch {
			// The changelog is optional; the version can still be chosen without it.
		} finally {
			loadingChangelog.value = false
		}
	}

	async function handleVersionHover(version: Labrinth.Versions.v2.Version) {
		if (version.changelog || isCurseForgeId(version.id)) return
		try {
			spliceVersionInCache(await client.labrinth.versions_v2.getVersion(version.id))
		} catch {
			// Prefetching only saves a wait later.
		}
	}

	function browse() {
		void router.push({
			path: `/browse/${type.value}`,
			query: { sid: toSshBrowseServerId(toValue(serverId)), wid: SSH_BROWSE_WORLD_ID },
		})
	}

	let resolveUnknownFileConfirmation: ((confirmed: boolean) => void) | null = null

	function confirmUnknownFileInstallation(fileName: string) {
		if (!appSettings.warnOnUnknownModpacks) return Promise.resolve(true)
		unknownFileName.value = fileName
		return new Promise<boolean>((resolve) => {
			resolveUnknownFileConfirmation = resolve
			void nextTick(() => unknownFileModal.value?.show())
		})
	}

	function resolveUnknownFileWarning(confirmed: boolean) {
		const resolve = resolveUnknownFileConfirmation
		resolveUnknownFileConfirmation = null
		unknownFileName.value = ''
		resolve?.(confirmed)
	}

	async function handleUnknownFileContinue(dontShowAgain: boolean) {
		if (dontShowAgain) {
			appSettings.warnOnUnknownModpacks = false
			try {
				const settings = await getSettings()
				settings.warn_on_unknown_modpacks = false
				await setSettings(settings)
			} catch (failure) {
				handleError(failure as Error)
			}
		}
		resolveUnknownFileWarning(true)
	}

	/**
	 * The kind of content a local file is: data packs are zip files, and jars are what the server's
	 * loader reads, mods or plugins. A server without a loader reads no jars.
	 */
	function kindOfFile(path: string): SshContentKind | null {
		if (path.toLowerCase().endsWith('.zip')) return 'datapack'
		return type.value === 'datapack' ? null : type.value
	}

	async function uploadFiles() {
		const extensions = type.value === 'datapack' ? ['zip'] : ['jar', 'zip']
		const paths = await pickLocalPaths('files', extensions)
		if (paths.length === 0) return

		const recognized = await Promise.all(
			paths.map((path) => is_file_on_modrinth(path).catch(() => true)),
		)
		const confirmed = new Map<SshContentKind, string[]>()
		for (const [index, path] of paths.entries()) {
			const kind = kindOfFile(path)
			if (!kind) continue
			const fileName = path.split(/[\\/]/).pop() ?? path
			if (recognized[index] || (await confirmUnknownFileInstallation(fileName))) {
				confirmed.set(kind, [...(confirmed.get(kind) ?? []), path])
			}
		}
		if (confirmed.size === 0) return

		try {
			const added: string[] = []
			for (const [kind, files] of confirmed) {
				added.push(
					...(await runOperation((operationId) =>
						addSshContentFiles(toValue(serverId), kind, files, operationId, () => undefined),
					)),
				)
			}
			const names = added.map((path) => nameFromFile(path.split('/').pop() ?? path))
			addNotification({
				type: 'success',
				title: formatMessage(messages.uploadedTitle),
				text:
					names.length === 1
						? formatMessage(messages.uploadedOne, { name: names[0] })
						: formatMessage(messages.uploadedMany, { count: names.length }),
			})
		} catch (failure) {
			notifyFailure(formatMessage(messages.failedToUpload), failure)
		} finally {
			void reload()
		}
	}

	async function shareItems(
		items: ContentItem[],
		format: 'names' | 'file-names' | 'urls' | 'markdown',
	) {
		const source = items.length > 0 ? items : contentItems.value
		let text: string
		switch (format) {
			case 'names':
				text = source.map((item) => item.project.title ?? item.file_name).join('\n')
				break
			case 'file-names':
				text = source.map((item) => item.file_name).join('\n')
				break
			case 'urls':
				text = source
					.filter((item) => !item.external)
					.map(projectWebUrl)
					.join('\n')
				break
			case 'markdown':
				text = source
					.map((item) => {
						const name = item.project.title ?? item.file_name
						return item.external ? name : `[${name}](${projectWebUrl(item)})`
					})
					.join('\n')
				break
		}
		await shareModal.value?.show(text)
	}

	function projectWebUrl(item: ContentItem) {
		return isCurseForgeId(item.project.id)
			? curseForgeWebUrl(item.project.slug ?? item.project.id, item.project_type)
			: `https://modrinth.com/${item.project_type}/${item.project.slug}`
	}

	function buildOverflowOptions(item: ContentItem): ButtonMenuOption[] {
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

	const overflowOptionsMemo = memoizePerItem(buildOverflowOptions, () => locale.value)

	function buildTableItem(item: ContentItem) {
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
		}
	}

	const tableItemMemo = memoizePerItem(buildTableItem, () => '')

	const context: ContentManagerContext = {
		items: contentItems,
		loading: computed(() => contentQuery.isLoading.value),
		error,
		managedContent,
		isPackLocked: ref(false),
		viewManagedContent,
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
		confirmDeleteItems,
		confirmAction,
		refresh: async () => {
			await contentQuery.refetch()
		},
		browse,
		uploadFiles: () => void uploadFiles(),
		hasUpdateSupport: true,
		versionSource: curseForgeVersionSource,
		updateItem: (id) => void updateItem(id),
		bulkUpdateSelections: bulkUpdate,
		bulkUpdatesInBackground: true,
		switchVersion: (item) => void switchVersion(item),
		getOverflowOptions: overflowOptionsMemo.get,
		shareItems: (items, format) => void shareItems(items, format),
		deletionContext: 'server',
		showEnvironmentWarnings: true,
		getItemId: (item) => item.id,
		mapToTableItem: tableItemMemo.get,
		filterPersistKey: `ssh-server:${toValue(serverId)}`,
	}

	return {
		context,
		contentQuery,
		ready,
		environmentModal,
		confirmModal: confirmation.modal,
		confirmationContent: confirmation.content,
		shareModal,
		unknownFileModal,
		updaterModal,
		unknownFileName,
		acceptConfirmation: confirmation.accept,
		hideConfirmation: confirmation.hide,
		relationEntriesOf,
		resolveUnknownFileWarning,
		handleUnknownFileContinue,
		updatingProject,
		updatingProjectVersions,
		loadingVersions: computed(() => projectVersionsQuery.isLoading.value),
		loadingChangelog,
		currentGameVersion: gameVersion,
		currentLoader: loader,
		isBusy,
		busyMessage,
		handleModalUpdate,
		handleVersionSelect,
		handleVersionHover,
		resetUpdateState,
		reload,
		managedContent,
		modpackContentModal,
	}
}
