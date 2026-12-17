<template>
	<div v-if="project" class="flex flex-col gap-4 p-6">
		<Teleport to="#sidebar-teleport-target">
			<ProjectSidebarCompatibility
				:project="sidebarProject"
				:tags="{ loaders: loaderTags, gameVersions: gameVersionTags }"
				class="project-sidebar-section"
			/>
			<ProjectSidebarLinks
				link-target="_blank"
				:project="sidebarLinks"
				class="project-sidebar-section"
			/>
			<ProjectSidebarTags :project="sidebarTags" class="project-sidebar-section" />
			<ProjectSidebarDetails
				:project="sidebarProject"
				link-target="_blank"
				hide-license
				hide-disclosures
				show-downloads
				class="project-sidebar-section"
			/>
		</Teleport>

		<div
			v-if="installContext"
			class="sticky top-0 z-20 -mx-6 -mt-6 rounded-tl-[--radius-xl] border-0 border-b border-solid border-surface-4 bg-surface-1 px-6 py-4"
		>
			<BrowseInstallHeader :install-context="headerInstallContext" />
		</div>
		<InstanceIndicator v-else-if="instance" :instance="instance" />

		<ProjectPageHeader :project="headerProject" :show-status-badge="false">
			<template #actions>
				<Button
					type="colored"
					color="brand"
					size="xl"
					native-type="button"
					:disabled="installDisabled"
					@click="installLatest"
				>
					<component :is="installIcon" :class="installIconClass" />
					{{ installLabel }}
				</Button>
				<ButtonLink
					v-tooltip="formatMessage(messages.openOnCurseForge)"
					type="outlined"
					size="xl"
					:href="project.website_url"
					target="_blank"
					class="!w-12 !px-0 !rounded-full"
				>
					<ExternalIcon />
				</ButtonLink>
			</template>
		</ProjectPageHeader>

		<NavTabs mode="local" :links="tabs" :active-index="tabIndex" @tab-click="onTabClick" />

		<div v-if="tab === 'description'">
			<ProjectTabSkeleton v-if="descriptionQuery.isPending.value" kind="description" />
			<div v-else class="markdown-body curseforge-description" v-html="description" />
		</div>
		<div v-else>
			<ProjectTabSkeleton v-if="filesQuery.isPending.value" kind="versions" />
			<ProjectPageVersions
				v-else
				:loaders="loaderTags"
				:game-versions="gameVersionTags"
				:versions="versions"
				:project="versionsProject"
			>
				<template #actions="{ version }">
					<IconButton
						v-tooltip="versionActionLabel(version.id)"
						type="quiet"
						color="green"
						:label="versionActionLabel(version.id)"
						:disabled="installBusy || isInstalled || isSelected(version.id)"
						@click.stop="() => installFile(version.id)"
					>
						<CheckIcon v-if="isSelected(version.id)" />
						<DownloadIcon v-else />
					</IconButton>
					<ButtonLink
						v-tooltip="formatMessage(messages.openOnCurseForge)"
						type="quiet"
						:href="fileUrl(version.id)"
						target="_blank"
						class="!w-9 !px-0 !rounded-full"
					>
						<ExternalIcon />
					</ButtonLink>
				</template>
			</ProjectPageVersions>
		</div>

		<SshInstallModpackModal
			v-if="serverInstallContent.isSshServer.value"
			ref="sshModpackModalRef"
			:server-id="serverInstallContent.sshServerId.value"
			@installed="router.push(sshServerPath(serverInstallContent.sshServerId.value ?? ''))"
		/>
		<SelectedProjectsFloatingBar v-if="installContext" :install-context="installContext" />
	</div>
	<div v-else-if="projectQuery.isError.value" class="flex flex-col items-center gap-2 p-12">
		<p class="m-0 text-secondary">{{ formatMessage(messages.loadError) }}</p>
		<Button type="outlined" @click="projectQuery.refetch()">
			{{ formatMessage(commonMessages.retryButton) }}
		</Button>
	</div>
	<div v-else class="flex flex-col gap-4 p-6">
		<PageHeaderSkeleton />
		<ProjectTabSkeleton kind="description" />
	</div>
</template>

<script setup lang="ts">
import { CheckIcon, DownloadIcon, ExternalIcon, SpinnerIcon } from '@modrinth/assets'
import {
	type BrowseInstallContentType,
	BrowseInstallHeader,
	Button,
	ButtonLink,
	commonMessages,
	defineMessages,
	getLatestMatchingInstallVersion,
	getTargetInstallPreferences,
	IconButton,
	injectNotificationManager,
	NavTabs,
	PageHeaderSkeleton,
	ProjectPageHeader,
	ProjectPageVersions,
	ProjectSidebarCompatibility,
	ProjectSidebarDetails,
	ProjectSidebarLinks,
	ProjectSidebarTags,
	SelectedProjectsFloatingBar,
	useVIntl,
} from '@modrinth/ui'
import { configuredXss } from '@modrinth/utils'
import { useQuery } from '@tanstack/vue-query'
import { computed, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'

import InstanceIndicator from '@/components/ui/InstanceIndicator.vue'
import { useAppSettings } from '@/composables/use-app-settings.ts'
import SshInstallModpackModal from '@/features/ssh-servers/modpack/install-modpack-modal.vue'
import { sshServerPath } from '@/features/ssh-servers/use-ssh-server-details'
import { get_installed_project_ids, getInstanceIconUrl } from '@/helpers/instance'
import { get_game_versions, get_loaders } from '@/helpers/tags'
import { instanceDetailQueryOptions, instanceKeys } from '@/pages/instance/query-options'
import { useServerInstallContent } from '@/platform/adapters/browse/server-install-content'
import { CURSEFORGE_ID_PREFIX, type CurseForgeFile } from '@/platform/app-lib/curseforge/types'
import { injectContentInstall } from '@/providers/content-install'
import { useBreadcrumb } from '@/shared/breadcrumbs'

import { toInstallVersion, toProjectStub } from './adapters'
import ProjectTabSkeleton from './project-tab.skeleton.vue'
import {
	curseforgeDescriptionQueryOptions,
	curseforgeFilesQueryOptions,
	curseforgeProjectQueryOptions,
} from './queries'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const route = useRoute()
const router = useRouter()
const { install: installVersion } = injectContentInstall()
const appSettings = useAppSettings()

const messages = defineMessages({
	descriptionTab: { id: 'app.curseforge.project.tab.description', defaultMessage: 'Description' },
	versionsTab: { id: 'app.curseforge.project.tab.versions', defaultMessage: 'Versions' },
	openOnCurseForge: {
		id: 'app.curseforge.project.open-on-curseforge',
		defaultMessage: 'Open on CurseForge',
	},
	loadError: {
		id: 'app.curseforge.project.load-error',
		defaultMessage: 'This project could not be loaded from CurseForge.',
	},
	selected: { id: 'app.curseforge.project.selected', defaultMessage: 'Selected' },
	noVersion: {
		id: 'app.curseforge.project.no-version',
		defaultMessage: 'This project has no version for {target}.',
	},
	backToBrowse: {
		id: 'app.curseforge.project.back-to-browse',
		defaultMessage: 'Back to discover',
	},
	backToInstance: {
		id: 'app.curseforge.project.back-to-instance',
		defaultMessage: 'Back to instance',
	},
})

const projectId = computed(() => `${CURSEFORGE_ID_PREFIX}${String(route.params.id)}`)

const projectQuery = useQuery(computed(() => curseforgeProjectQueryOptions(projectId.value)))
const filesQuery = useQuery(computed(() => curseforgeFilesQueryOptions(projectId.value)))
const descriptionQuery = useQuery(
	computed(() => curseforgeDescriptionQueryOptions(projectId.value)),
)
const project = computed(() => projectQuery.data.value ?? null)
const files = computed<CurseForgeFile[]>(() => filesQuery.data.value ?? [])
const description = computed(() => configuredXss.process(descriptionQuery.data.value ?? ''))

const [loaderTags, gameVersionTags] = await Promise.all([
	get_loaders().catch(() => []),
	get_game_versions().catch(() => []),
])

const projectType = computed(() => project.value?.project_type ?? 'mod')

const contentType = computed(() => projectType.value as BrowseInstallContentType)

const serverSetupModalRef = ref(null)
const sshModpackModalRef = ref<InstanceType<typeof SshInstallModpackModal> | null>(null)
const serverInstallContent = useServerInstallContent({
	serverSetupModalRef,
	sshModpackModalRef,
	inheritBreadcrumbServer: true,
})
serverInstallContent.watchServerContextChanges()
await serverInstallContent.initServerContext()

const instanceId = computed(() => String(route.query.i ?? ''))
const instanceQuery = useQuery(
	computed(() => ({
		...instanceDetailQueryOptions(instanceId.value),
		enabled: !!instanceId.value,
	})),
)
const instance = computed(() => instanceQuery.data.value ?? null)

const projectBreadcrumbLabel = computed(
	() => project.value?.name ?? formatMessage(commonMessages.loadingLabel),
)
useBreadcrumb({
	slot: 'project',
	id: () => `curseforge-project:${projectId.value}`,
	label: projectBreadcrumbLabel,
	visual: () => ({
		type: 'image' as const,
		src: project.value?.icon_url ?? undefined,
		alt: projectBreadcrumbLabel.value,
		tintBy: projectId.value,
	}),
	to: () => route.fullPath,
})

const installing = ref(false)
const installedHere = ref(false)
const installedInstanceProjectIdsQuery = useQuery({
	queryKey: computed(() => instanceKeys.installedProjectIds(instanceId.value, 'content')),
	queryFn: () => get_installed_project_ids(instanceId.value),
	enabled: computed(() => !!instanceId.value),
	staleTime: 0,
})

const backUrl = computed(() => {
	const browsePath = route.query.b
	if (typeof browsePath === 'string' && browsePath.startsWith('/browse/')) return browsePath
	if (serverInstallContent.isServerContext.value) return serverInstallContent.serverBackUrl.value
	if (instanceId.value) return `/instance/${encodeURIComponent(instanceId.value)}`
	return `/browse/${projectType.value}`
})
const backLabel = computed(() =>
	serverInstallContent.isServerContext.value
		? serverInstallContent.serverBackLabel.value
		: formatMessage(instanceId.value ? messages.backToInstance : messages.backToBrowse),
)

const installContext = computed(() => {
	const serverData = serverInstallContent.serverContextServerData.value
	if (serverData) {
		return {
			name: serverData.name,
			loader: serverInstallContent.serverContextPlatform.value.loader ?? '',
			gameVersion: serverInstallContent.serverContextPlatform.value.gameVersion ?? '',
			serverId: serverInstallContent.serverIdQuery.value,
			upstream: serverData.upstream,
			...serverInstallContent.serverContextHeaderIcon.value,
			isMedal: serverData.is_medal,
			backUrl: backUrl.value,
			backLabel: backLabel.value,
			heading: serverInstallContent.serverBrowseHeading.value,
			queuedCount: serverInstallContent.queuedServerInstallCount.value,
			selectedProjects: serverInstallContent.selectedServerInstallProjects.value,
			isInstallingSelected: serverInstallContent.isInstallingQueuedServerInstalls.value,
			skipNonEssentialWarnings: appSettings.skipNonEssentialWarnings,
			installProgress: serverInstallContent.queuedInstallProgress.value,
			clearQueued: serverInstallContent.clearQueuedServerInstalls,
			clearSelected: serverInstallContent.clearQueuedServerInstalls,
			discardSelectedAndBack: serverInstallContent.discardQueuedServerInstallsAndBack,
			installSelected: serverInstallContent.installQueuedServerInstallsAndBack,
		}
	}
	if (instance.value) {
		return {
			name: instance.value.name,
			loader: instance.value.loader,
			gameVersion: instance.value.game_version,
			iconSrc: getInstanceIconUrl(instance.value.icon_path),
			backUrl: backUrl.value,
			backLabel: backLabel.value,
			heading: formatMessage(commonMessages.installingContentLabel),
		}
	}
	return null
})

/**
 * Going back from a project returns to browse, where the selection is still shown, so the header
 * skips the "selected projects not installed yet" prompt that would otherwise leave to the server.
 */
const headerInstallContext = computed(() => {
	const context = installContext.value
	if (!context) return null
	return { ...context, selectedProjects: [], isInstallingSelected: false }
})

const headerProject = computed(() =>
	toProjectStub({
		id: projectId.value,
		slug: project.value?.slug ?? '',
		title: project.value?.name ?? '',
		description: project.value?.summary ?? '',
		icon_url: project.value?.icon_url,
		raw_icon_url: project.value?.icon_url,
		downloads: project.value?.downloads ?? 0,
		followers: project.value?.likes ?? 0,
		categories: project.value?.categories.map((category) => category.slug) ?? [],
	}),
)
const sidebarLinks = computed(() => ({
	issues_url: project.value?.issues_url ?? '',
	source_url: project.value?.source_url ?? '',
	wiki_url: project.value?.wiki_url ?? '',
	discord_url: '',
	site_url: project.value?.website_url,
	donation_urls: [],
}))
const environmentSides = {
	client: { client_side: 'required', server_side: 'unsupported' },
	server: { client_side: 'unsupported', server_side: 'required' },
	both: { client_side: 'required', server_side: 'required' },
	unknown: { client_side: 'unknown', server_side: 'unknown' },
} as const
const sidebarProject = computed(() =>
	toProjectStub({
		id: projectId.value,
		title: project.value?.name ?? '',
		icon_url: project.value?.icon_url,
		raw_icon_url: project.value?.icon_url,
		project_type: projectType.value,
		actualProjectType: projectType.value,
		loaders: project.value?.loaders ?? [],
		game_versions: project.value?.game_versions ?? [],
		versions: files.value.map((file) => file.id),
		...environmentSides[project.value?.environment ?? 'unknown'],
		downloads: project.value?.downloads ?? 0,
		followers: project.value?.likes ?? 0,
		published: project.value?.date_created ?? '',
		updated: project.value?.date_modified ?? '',
	}),
)
const sidebarTags = computed(() => ({
	categories: project.value?.categories.map((category) => category.slug) ?? [],
	additional_categories: [],
}))
const versionsProject = computed(() => ({
	id: projectId.value,
	slug: project.value?.slug,
	project_type: projectType.value,
}))
const versions = computed(() =>
	files.value.map((file) => ({
		...toInstallVersion(file),
		displayUrlEnding: file.id,
		files: [
			{
				hashes: { sha1: file.sha1 ?? '', sha512: '' },
				url: '',
				filename: file.file_name,
				primary: true,
				size: file.size,
			},
		],
	})),
)

const tab = ref<'description' | 'versions'>('description')
const tabs = computed(() => [
	{ label: formatMessage(messages.descriptionTab), href: 'description' },
	{ label: formatMessage(messages.versionsTab), href: 'versions' },
])
const tabIndex = computed(() => (tab.value === 'description' ? 0 : 1))
function onTabClick(_index: number, selected: { href?: string }) {
	tab.value = selected.href === 'versions' ? 'versions' : 'description'
}

const queuedVersionId = computed(
	() => serverInstallContent.getQueuedServerInstallPlans().get(projectId.value)?.versionId ?? null,
)
const isServer = computed(() => !!serverInstallContent.serverContextServerData.value)
const isInstalled = computed(
	() =>
		installedHere.value ||
		(projectType.value !== 'modpack' &&
			!!installedInstanceProjectIdsQuery.data.value?.includes(projectId.value)) ||
		(isServer.value &&
			projectType.value !== 'modpack' &&
			serverInstallContent.serverContentProjectIds.value.has(projectId.value)),
)
const installBusy = computed(
	() => installing.value || serverInstallContent.isInstallingQueuedServerInstalls.value,
)
const installDisabled = computed(
	() =>
		installBusy.value ||
		isInstalled.value ||
		(isServer.value && !!queuedVersionId.value) ||
		files.value.length === 0,
)
const installIcon = computed(() =>
	installBusy.value && !isInstalled.value
		? SpinnerIcon
		: isInstalled.value || queuedVersionId.value
			? CheckIcon
			: DownloadIcon,
)
const installIconClass = computed(() =>
	installBusy.value && !isInstalled.value ? 'animate-spin' : undefined,
)
const installLabel = computed(() => {
	if (isInstalled.value) return formatMessage(commonMessages.installedLabel)
	if (isServer.value && queuedVersionId.value) return formatMessage(messages.selected)
	if (installBusy.value) return formatMessage(commonMessages.installingLabel)
	return formatMessage(commonMessages.installButton)
})

function isSelected(fileId: string) {
	return isServer.value && queuedVersionId.value === fileId
}

function versionActionLabel(fileId: string) {
	return isSelected(fileId)
		? formatMessage(messages.selected)
		: formatMessage(commonMessages.installButton)
}

function fileUrl(fileId: string) {
	return files.value.find((file) => file.id === fileId)?.website_url ?? project.value?.website_url
}

function targetOf(): { gameVersion?: string | null; loader?: string | null } {
	if (isServer.value) return serverInstallContent.serverContextPlatform.value
	if (instance.value) {
		return { gameVersion: instance.value.game_version, loader: instance.value.loader }
	}
	return {}
}

function latestFile(): CurseForgeFile | null {
	const target = getTargetInstallPreferences(targetOf(), projectType.value)
	const version = getLatestMatchingInstallVersion(
		files.value.map(toInstallVersion),
		target,
		instance.value?.update_channel ?? 'release',
	)
	return files.value.find((file) => file.id === version?.id) ?? null
}

async function installLatest() {
	const hasTarget = isServer.value || !!instance.value
	const file = hasTarget ? latestFile() : null
	if (hasTarget && !file) {
		handleError(
			new Error(
				formatMessage(messages.noVersion, {
					target: [targetOf().loader, targetOf().gameVersion].filter(Boolean).join(' '),
				}),
			),
		)
		return
	}
	await installFile(file?.id ?? null)
}

async function installFile(fileId: string | null) {
	installing.value = true
	if (isServer.value) {
		try {
			const file = files.value.find((candidate) => candidate.id === fileId)
			if (file && project.value) await queueForServer(file)
		} catch (error) {
			handleError(error instanceof Error ? error : new Error(String(error)))
		} finally {
			installing.value = false
		}
		return
	}
	await installVersion(
		projectId.value,
		fileId,
		instance.value?.id ?? null,
		'CurseForgeProjectPage',
		(versionId, installedProjectIds) => {
			installing.value = false
			const installedIds = installedProjectIds ?? [projectId.value]
			if (versionId && projectType.value !== 'modpack' && installedIds.includes(projectId.value)) {
				installedHere.value = true
			}
		},
		(createdInstanceId) => {
			void router.push(`/instance/${encodeURIComponent(createdInstanceId)}`)
		},
	).catch((error) => {
		installing.value = false
		handleError(error)
	})
}

async function queueForServer(file: CurseForgeFile) {
	if (projectType.value === 'modpack') {
		await serverInstallContent.openServerModpackInstallFlow({
			contentType: 'modpack',
			projectId: projectId.value,
			versionId: file.id,
			name: project.value?.name ?? '',
			iconUrl: project.value?.icon_url ?? undefined,
		})
		return
	}
	const plan = {
		project: {
			project_id: projectId.value,
			name: project.value?.name,
			icon_url: project.value?.icon_url,
		} as never,
		projectId: projectId.value,
		versionId: file.id,
		contentType: contentType.value,
		preferences: {},
		source: 'target' as const,
	}
	const plans = new Map(serverInstallContent.getQueuedServerInstallPlans())
	plans.set(projectId.value, plan)
	serverInstallContent.setQueuedServerInstallPlans(plans)
	try {
		await serverInstallContent.resolveQueuedServerInstallPlan(plan)
	} catch (error) {
		serverInstallContent.removeQueuedServerInstall(projectId.value)
		throw error
	}
}
</script>

<style scoped>
.project-sidebar-section {
	@apply flex flex-col gap-2 border-0 border-b-[1px] border-solid border-[--brand-gradient-border] p-4;
}

.curseforge-description :deep(img) {
	height: auto;
}
</style>
