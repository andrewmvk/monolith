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
	</div>
</template>

<script setup lang="ts">
import {
	BoxesIcon,
	DatabaseBackupIcon,
	FolderOpenIcon,
	GameIcon,
	LayoutTemplateIcon,
	LinkIcon,
	MinecraftServerIcon,
	MoreVerticalIcon,
	PackageIcon,
	PlayIcon,
	ServerStackIcon,
	SettingsIcon,
} from '@modrinth/assets'
import {
	ButtonLink,
	type ButtonMenuOption,
	commonMessages,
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
import { refreshServerPublication } from '@/platform/app-lib/server-invites/commands'
import { provideBreadcrumbParent, useBreadcrumb, useRootBreadcrumb } from '@/shared/breadcrumbs'

import { provideSshInlineBackup } from '../backups/provide-ssh-inline-backup'
import { toSshBrowseServerId } from '../browse-context'
import SshServerStopButton from '../console/server-stop-button.vue'
import { useSshPackTransfer } from '../content/use-ssh-pack-transfer'
import { sshServerQueryOptions } from '../queries'
import SshServerSettingsModal from '../settings-modal/index.vue'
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
	moreActions: { id: 'instance.action.more-actions', defaultMessage: 'More actions' },
	exportModpack: {
		id: 'instance.action.export-modpack',
		defaultMessage: 'Export modpack',
	},
	exportNeedsVersion: {
		id: 'app.ssh-servers.page.export-needs-version',
		defaultMessage: 'Set the Minecraft version of this server in its settings to export it',
	},
	overviewTab: { id: 'app.ssh-servers.page.tabs.overview', defaultMessage: 'Overview' },
	contentTab: { id: 'app.instance.tab.content', defaultMessage: 'Content' },
	filesTab: { id: 'app.instance.tab.files', defaultMessage: 'Files' },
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

const serverId = computed(() => {
	const raw = displayedRoute.value.params.serverId
	return Array.isArray(raw) ? (raw[0] ?? '') : (raw ?? '')
})

const serverQuery = useQuery(computed(() => sshServerQueryOptions(serverId.value)))
const server = computed(() => serverQuery.data.value ?? undefined)
const capabilities = computed(() => (server.value ? describeCapabilities(server.value) : null))

const iconSrc = useSshServerIcon(serverId)

const settingsModal = ref<InstanceType<typeof SshServerSettingsModal>>()

watch(
	serverId,
	(id) => {
		if (id) void refreshServerPublication(id).catch(() => undefined)
	},
	{ immediate: true },
)

const exportModal = ref<InstanceType<typeof ExportModal>>()
const packTransfer = useSshPackTransfer()

const moreActions = computed<ButtonMenuOption[]>(() => [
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

const navLinks = computed(() => {
	const base = sshServerPath(serverId.value)
	return [
		{
			label: formatMessage(messages.overviewTab),
			href: base,
			icon: LayoutTemplateIcon,
			subpages: [],
		},
		{
			label: formatMessage(commonMessages.playButton),
			href: `${base}/play`,
			icon: PlayIcon,
			subpages: [],
		},
		{
			label: formatMessage(messages.contentTab),
			href: `${base}/content`,
			icon: BoxesIcon,
			subpages: [],
		},
		{
			label: formatMessage(messages.filesTab),
			href: `${base}/files`,
			icon: FolderOpenIcon,
			subpages: [],
		},
		{
			label: formatMessage(messages.backupsTab),
			href: `${base}/backups`,
			icon: DatabaseBackupIcon,
			subpages: [],
		},
	]
})

provideSshInlineBackup(serverId)

provideSshServerPage({
	server,
	openSettings: (tab) => settingsModal.value?.show(tab),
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
