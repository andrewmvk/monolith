<template>
	<div class="h-full w-full pt-6">
		<div
			v-if="server"
			class="relative mx-auto box-border flex min-h-[calc(100svh-100px)] w-full min-w-0 flex-col gap-4 px-6 pb-6"
		>
			<PageHeader :title="server.name">
				<template #leading>
					<ServerIcon :image="iconSrc" class="size-16 !rounded-xl" />
				</template>

				<template #badges>
					<PageHeaderBadgeItem :icon="ServerStackIcon">
						{{ formatMessage(messages.selfHostedBadge) }}
					</PageHeaderBadgeItem>
					<ServerCapabilityBadges
						v-if="capabilities"
						:sftp="capabilities.sftp"
						:commands="capabilities.commands"
						:label="capabilities.description"
					/>
				</template>

				<template #metadata>
					<PageHeaderMetadata>
						<PageHeaderMetadataItem
							v-if="server.loader"
							:icon="TagIcon"
							:icon-props="{ tag: server.loader, enforceType: 'loader' }"
						>
							{{ formatLoaderLabel(server.loader) }} {{ server.game_version }}
						</PageHeaderMetadataItem>
						<PageHeaderMetadataItem v-else-if="server.game_version" :icon="GameIcon">
							{{ formatMessage(messages.minecraftVersion, { version: server.game_version }) }}
						</PageHeaderMetadataItem>
						<PageHeaderMetadataItem
							v-if="server.join_address"
							:icon="LinkIcon"
							:tooltip="formatMessage(messages.copyAddress)"
							:action="copyAddress"
						>
							{{ server.join_address }}
						</PageHeaderMetadataItem>
					</PageHeaderMetadata>
				</template>

				<template #actions>
					<PageHeaderActions>
						<SshServerStopButton />
						<IconButton
							v-tooltip="formatMessage(messages.settings)"
							size="xl"
							:label="formatMessage(messages.settings)"
							native-type="button"
							@click="settingsModal?.show()"
						>
							<SettingsIcon />
						</IconButton>
						<TeleportOverflowMenu
							type="quiet"
							size="xl"
							:label="formatMessage(messages.moreActions)"
							:tooltip="formatMessage(messages.moreActions)"
							:options="moreActions"
						>
							<MoreVerticalIcon />
						</TeleportOverflowMenu>
					</PageHeaderActions>
				</template>
			</PageHeader>

			<div class="-mb-3">
				<NavTabs :links="navLinks" replace page-nav />
			</div>

			<div class="w-full flex-1">
				<RouterView :route="displayedRoute" />
			</div>
		</div>

		<EmptyState
			v-else-if="serverQuery.isSuccess.value"
			type="empty"
			:heading="formatMessage(messages.notFoundHeading)"
			:description="formatMessage(messages.notFoundDescription)"
		>
			<template #actions>
				<ButtonLink to="/hosting/manage">
					{{ formatMessage(messages.backToServers) }}
				</ButtonLink>
			</template>
		</EmptyState>

		<SshServerSettingsModal v-if="server" ref="settingsModal" :server="server" />
		<ExportModal
			v-if="server"
			ref="exportModal"
			:instance="{ id: server.id, name: server.name }"
			:load-candidates="loadExportCandidates"
			:run-export="runExport"
		/>
		<SshImportPackModal v-if="server" ref="importModal" :server="server" />
		<SshDetectedInstallationModal ref="detectedModal" @accept="acceptDetected" />
	</div>
</template>

<script setup lang="ts">
import {
	BoxesIcon,
	DatabaseBackupIcon,
	FolderOpenIcon,
	GameIcon,
	ImportIcon,
	LayoutTemplateIcon,
	LinkIcon,
	MinecraftServerIcon,
	MoreVerticalIcon,
	PackageIcon,
	ServerStackIcon,
	SettingsIcon,
} from '@modrinth/assets'
import {
	ButtonLink,
	type ButtonMenuOption,
	defineMessages,
	EmptyState,
	formatLoaderLabel,
	IconButton,
	injectNotificationManager,
	NavTabs,
	PageHeader,
	PageHeaderActions,
	PageHeaderBadgeItem,
	PageHeaderMetadata,
	PageHeaderMetadataItem,
	ServerCapabilityBadges,
	ServerIcon,
	TagIcon,
	TeleportOverflowMenu,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, nextTick, ref, shallowRef, watch } from 'vue'
import { RouterView, useRoute, useRouter } from 'vue-router'

import ExportModal from '@/components/ui/ExportModal.vue'
import type { SshDetectedInstallation } from '@/platform/app-lib/ssh-install/types'
import { provideBreadcrumbParent, useBreadcrumb, useRootBreadcrumb } from '@/shared/breadcrumbs'

import { provideSshInlineBackup } from '../backups/provide-ssh-inline-backup'
import { toSshBrowseServerId } from '../browse-context'
import SshServerStopButton from '../console/server-stop-button.vue'
import SshImportPackModal from '../content/import-pack-modal.vue'
import { useSshPackTransfer } from '../content/use-ssh-pack-transfer'
import SshDetectedInstallationModal from '../installation/detected-installation-modal.vue'
import {
	detectedInstallationChange,
	useInstallationDiscovery,
} from '../installation/use-installation-discovery'
import { useSshInstall } from '../installation/use-ssh-install'
import { sshServerQueryOptions } from '../queries'
import SshServerSettingsModal from '../settings-modal/index.vue'
import { useSshRouteServerId } from '../use-ssh-route-server-id'
import { sshServerPath, useSshServerDetails } from '../use-ssh-server-details'
import { useSshServerIcon } from '../use-ssh-server-icon'
import { provideSshServerPage } from './context'

const { formatMessage } = useVIntl()
const { addNotification } = injectNotificationManager()
const { describeCapabilities } = useSshServerDetails()
const route = useRoute()
const router = useRouter()

/**
 * The page stays mounted while the route to another page, such as a project, is still loading.
 * Its router view keeps showing the last route of this server, because otherwise it would render
 * the child page of the next route without the props that page expects.
 */
const displayedRoute = shallowRef(router.currentRoute.value)
watch(
	() => router.currentRoute.value,
	(next) => {
		if (next.matched.some((record) => record.path === '/hosting/manage/ssh/:serverId')) {
			displayedRoute.value = next
		}
	},
)

const messages = defineMessages({
	selfHostedBadge: { id: 'app.ssh-servers.page.self-hosted-badge', defaultMessage: 'Self-hosted' },
	minecraftVersion: {
		id: 'app.ssh-servers.page.minecraft-version',
		defaultMessage: 'Minecraft {version}',
	},
	copyAddress: {
		id: 'app.ssh-servers.page.copy-address',
		defaultMessage: 'Copy server address',
	},
	addressCopiedTitle: {
		id: 'app.ssh-servers.page.address-copied-title',
		defaultMessage: 'Server address copied',
	},
	addressCopiedText: {
		id: 'app.ssh-servers.page.address-copied-text',
		defaultMessage: "The server's address has been copied to your clipboard.",
	},
	settings: { id: 'app.ssh-servers.page.settings', defaultMessage: 'Server settings' },
	moreActions: { id: 'app.ssh-servers.page.more-actions', defaultMessage: 'More actions' },
	importModpack: {
		id: 'app.ssh-servers.page.import-modpack',
		defaultMessage: 'Import modpack',
	},
	exportModpack: {
		id: 'app.ssh-servers.page.export-modpack',
		defaultMessage: 'Export modpack',
	},
	exportNeedsVersion: {
		id: 'app.ssh-servers.page.export-needs-version',
		defaultMessage: 'Set the Minecraft version of this server in its settings to export it',
	},
	overviewTab: { id: 'app.ssh-servers.page.tabs.overview', defaultMessage: 'Overview' },
	contentTab: { id: 'app.ssh-servers.page.tabs.content', defaultMessage: 'Content' },
	filesTab: { id: 'app.ssh-servers.page.tabs.files', defaultMessage: 'Files' },
	backupsTab: { id: 'app.ssh-servers.page.tabs.backups', defaultMessage: 'Backups' },
	notFoundHeading: {
		id: 'app.ssh-servers.page.not-found-heading',
		defaultMessage: 'Server not found',
	},
	notFoundDescription: {
		id: 'app.ssh-servers.page.not-found-description',
		defaultMessage: 'This server is no longer saved in Monolith.',
	},
	backToServers: { id: 'app.ssh-servers.page.back-to-servers', defaultMessage: 'Back to servers' },
})

const serverId = useSshRouteServerId()

const serverQuery = useQuery(computed(() => sshServerQueryOptions(serverId.value)))
const server = computed(() => serverQuery.data.value ?? undefined)
const capabilities = computed(() => (server.value ? describeCapabilities(server.value) : null))

const iconSrc = useSshServerIcon(serverId)

const settingsModal = ref<InstanceType<typeof SshServerSettingsModal>>()
const detectedModal = ref<InstanceType<typeof SshDetectedInstallationModal>>()
const { saveInstallation } = useSshInstall()

const { detect: detectInstallation, detecting: detectingInstallation } = useInstallationDiscovery(
	server,
	(found) => detectedModal.value?.show(found),
)

async function acceptDetected(found: SshDetectedInstallation) {
	const current = server.value
	if (current) await saveInstallation(current, detectedInstallationChange(current, found))
}
const exportModal = ref<InstanceType<typeof ExportModal>>()
const importModal = ref<InstanceType<typeof SshImportPackModal>>()
const packTransfer = useSshPackTransfer()

const moreActions = computed<ButtonMenuOption[]>(() => [
	{
		id: 'import-modpack',
		label: formatMessage(messages.importModpack),
		icon: ImportIcon,
		action: () => void importModal.value?.show(),
	},
	{
		id: 'export-modpack',
		label: formatMessage(messages.exportModpack),
		icon: PackageIcon,
		disabled: !server.value?.game_version,
		tooltip: server.value?.game_version ? undefined : formatMessage(messages.exportNeedsVersion),
		action: () => exportModal.value?.show(),
	},
])

function loadExportCandidates(path?: string) {
	return packTransfer.listExportCandidates(serverId.value, path ?? null)
}

function runExport(request: {
	outputPath: string
	included: string[]
	excluded: string[]
	version: string
	description: string
	name: string
}) {
	const current = server.value
	if (!current) return Promise.resolve(false)
	return packTransfer.exportPack(current, {
		destination: request.outputPath,
		included: request.included,
		excluded: request.excluded,
		name: request.name,
		version_id: request.version,
		summary: request.description,
	})
}

const navLinks = computed(() => [
	{
		label: formatMessage(messages.overviewTab),
		href: sshServerPath(serverId.value),
		icon: LayoutTemplateIcon,
		subpages: [],
	},
	{
		label: formatMessage(messages.contentTab),
		href: `${sshServerPath(serverId.value)}/content`,
		icon: BoxesIcon,
		subpages: [],
	},
	{
		label: formatMessage(messages.filesTab),
		href: `${sshServerPath(serverId.value)}/files`,
		icon: FolderOpenIcon,
		subpages: [],
	},
	{
		label: formatMessage(messages.backupsTab),
		href: `${sshServerPath(serverId.value)}/backups`,
		icon: DatabaseBackupIcon,
		subpages: [],
	},
])

provideSshInlineBackup(serverId)

provideSshServerPage({
	server,
	openSettings: (tab) => settingsModal.value?.show(tab),
	detectInstallation,
	detectingInstallation,
})

watch(
	() => [server.value?.id, route.query.openSettings] as const,
	async ([id, tab]) => {
		if (!id || typeof tab !== 'string') return
		await nextTick()
		settingsModal.value?.show(tab === 'installation' ? tab : undefined)
		void router.replace({ query: { ...route.query, openSettings: undefined } })
	},
	{ immediate: true },
)

const hostingBreadcrumb = useRootBreadcrumb({
	slot: 'root',
	id: 'servers',
	label: 'Hosting',
	to: '/hosting/manage/',
	visual: { type: 'icon', component: ServerStackIcon },
})
const serverBreadcrumb = useBreadcrumb(
	{
		slot: 'server',
		id: () => `server:${toSshBrowseServerId(serverId.value)}`,
		label: () => server.value?.name ?? '',
		visual: () => ({
			type: 'image',
			src: iconSrc.value ?? MinecraftServerIcon,
			alt: server.value?.name ?? '',
		}),
		to: () => sshServerPath(serverId.value),
	},
	{ parent: hostingBreadcrumb },
)
provideBreadcrumbParent(serverBreadcrumb)

async function copyAddress() {
	const address = server.value?.join_address
	if (!address) return
	await navigator.clipboard.writeText(address)
	addNotification({
		title: formatMessage(messages.addressCopiedTitle),
		text: formatMessage(messages.addressCopiedText),
		type: 'success',
	})
}
</script>
