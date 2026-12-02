<template>
	<InstallationSettingsLayout ref="layout">
		<template #unlinked-extra-buttons>
			<Button
				v-tooltip="busy ? busyMessage : undefined"
				:disabled="busy || detecting"
				@click="detect(true)"
			>
				<SpinnerIcon v-if="detecting" class="animate-spin" />
				<SearchIcon v-else class="size-5" />
				{{ formatMessage(messages.detectButton) }}
			</Button>
		</template>

		<template #edit-actions="{ platform, gameVersion, loaderVersionId, valid }">
			<Button
				v-tooltip="installTooltip(platform) ?? (busy ? busyMessage : undefined)"
				:disabled="!valid || busy || !!installTooltip(platform)"
				@click="askInstall(platform, gameVersion, loaderVersionId)"
			>
				<DownloadIcon class="size-5" />
				{{ formatMessage(messages.installButton) }}
			</Button>
		</template>

		<template #extra>
			<div class="flex flex-col gap-2.5">
				<span class="text-lg font-semibold text-contrast">
					{{ formatMessage(messages.installModpackTitle) }}
				</span>
				<div class="flex flex-wrap gap-2">
					<Button
						v-tooltip="busy ? busyMessage : undefined"
						:disabled="busy"
						@click="browseModpacks"
					>
						<CompassIcon class="size-5" />
						{{ formatMessage(messages.browseModpacks) }}
					</Button>
					<Button
						v-tooltip="busy ? busyMessage : undefined"
						:disabled="busy"
						@click="installFromFile"
					>
						<FolderOpenIcon class="size-5" />
						{{ formatMessage(messages.installFromFile) }}
					</Button>
				</div>
				<span class="text-primary">{{ formatMessage(messages.installModpackDescription) }}</span>
			</div>
		</template>

		<template #extra-modals>
			<Teleport to="body">
				<div class="relative z-[100]">
					<SshInstallServerModal ref="installModal" :server="server" @install="runInstall" />
					<SshDetectedInstallationModal ref="detectedModal" @accept="acceptDetected" />
					<SshInstallModpackModal
						ref="modpackModal"
						:server-id="server.id"
						@installed="closeModal"
					/>
				</div>
			</Teleport>
		</template>
	</InstallationSettingsLayout>
</template>

<script setup lang="ts">
import type { Labrinth } from '@modrinth/api-client'
import {
	CompassIcon,
	DownloadIcon,
	FolderOpenIcon,
	SearchIcon,
	SpinnerIcon,
} from '@modrinth/assets'
import {
	Button,
	commonMessages,
	defineMessages,
	formatLoaderLabel,
	injectNotificationManager,
	InstallationSettingsLayout,
	provideInstallationSettings,
	useVIntl,
} from '@modrinth/ui'
import { computed, onMounted, ref, useTemplateRef } from 'vue'
import { useRouter } from 'vue-router'

import {
	curseForgeVersionSource,
	isCurseForgeId,
	projectPagePath,
} from '@/features/curseforge/adapters'
import { get_project_versions, get_version } from '@/helpers/cache'
import type { SshModpackSource } from '@/platform/app-lib/ssh-content/types'
import { detectSshInstallation } from '@/platform/app-lib/ssh-install/commands'
import type {
	SshDetectedInstallation,
	SshInstallationChange,
} from '@/platform/app-lib/ssh-install/types'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'
import { pickLocalPaths } from '@/platform/native-paths'

import { SSH_BROWSE_WORLD_ID, toSshBrowseServerId } from '../browse-context'
import { describeSshError } from '../error-messages'
import SshInstallModpackModal from '../modpack/install-modpack-modal.vue'
import { useSshModpackProject } from '../modpack/use-modpack-project'
import { useSshModpackInstall } from '../modpack/use-ssh-modpack-install'
import { injectSshServerSettings } from '../settings-modal/context'
import { platformHasLoaderVersion, SSH_PLATFORMS, useInstallationCatalog } from './catalog'
import SshDetectedInstallationModal from './detected-installation-modal.vue'
import SshInstallServerModal from './install-server-modal.vue'
import { detectedInstallationChange } from './use-installation-discovery'
import { useSshInstall, useSshInstallPlatforms } from './use-ssh-install'

const props = defineProps<{
	server: SshServer
}>()

const { formatMessage } = useVIntl()
const { addNotification } = injectNotificationManager()
const router = useRouter()
const { closeModal } = injectSshServerSettings()
const { installServer, saveInstallation } = useSshInstall()
const { installModpack, unlinkModpack } = useSshModpackInstall()
const { platforms, supportFor } = useSshInstallPlatforms()

const layout = useTemplateRef<InstanceType<typeof InstallationSettingsLayout>>('layout')
const installModal = ref<InstanceType<typeof SshInstallServerModal>>()
const detectedModal = ref<InstanceType<typeof SshDetectedInstallationModal>>()
const modpackModal = ref<InstanceType<typeof SshInstallModpackModal>>()

const messages = defineMessages({
	detectButton: {
		id: 'app.ssh-servers.installation.detect-button',
		defaultMessage: 'Detect from server',
	},
	detectFailed: {
		id: 'app.ssh-servers.installation.detect-failed',
		defaultMessage: 'Could not look at the server',
	},
	detectNothing: {
		id: 'app.ssh-servers.installation.detect-nothing',
		defaultMessage: 'Nothing detected',
	},
	detectNothingText: {
		id: 'app.ssh-servers.installation.detect-nothing-text',
		defaultMessage:
			'The files on the server do not say which loader or Minecraft version it runs. Choose them with Edit.',
	},
	installButton: {
		id: 'app.ssh-servers.installation.install-button',
		defaultMessage: 'Install on server',
	},
	needsJava: {
		id: 'app.ssh-servers.installation.needs-java',
		defaultMessage:
			'{platform} is installed by running its installer with Java on the server, which Monolith cannot do over SFTP. Install it on your host, then save its version here so content matches it.',
	},
	needsBuild: {
		id: 'app.ssh-servers.installation.needs-build',
		defaultMessage:
			'{platform} has no server jar to download, since it is built on your host. Build it there, then save its version here so content matches it.',
	},
	unknownPlatform: {
		id: 'app.ssh-servers.installation.unknown-platform',
		defaultMessage: '{platform} cannot be installed from here.',
	},
	installing: {
		id: 'app.ssh-servers.installation.busy',
		defaultMessage: 'The server is being set up. Wait for it to finish.',
	},
	notSet: { id: 'app.ssh-servers.installation.not-set', defaultMessage: 'Not set' },
	loaderVersion: {
		id: 'app.ssh-servers.installation.loader-version',
		defaultMessage: '{loader} version',
	},
	editWarning: {
		id: 'app.ssh-servers.installation.edit-warning',
		defaultMessage:
			'Saving only records what the server runs, so content is matched to it. Use Install on server to put the server jar on it.',
	},
	installModpackTitle: {
		id: 'app.ssh-servers.installation.install-modpack-title',
		defaultMessage: 'Install a modpack',
	},
	installModpackDescription: {
		id: 'app.ssh-servers.installation.install-modpack-description',
		defaultMessage:
			'Sets the server up from a modpack: its loader and Minecraft version, its server jar when Monolith can install it, and its mods, plugins and files. Content already on the server is replaced after you confirm.',
	},
	browseModpacks: {
		id: 'app.ssh-servers.installation.browse-modpacks',
		defaultMessage: 'Browse modpacks',
	},
	installFromFile: {
		id: 'app.ssh-servers.installation.install-from-file',
		defaultMessage: 'Install from file',
	},
	failedToLoadVersions: {
		id: 'app.ssh-servers.installation.failed-to-load-versions',
		defaultMessage: 'Failed to load versions',
	},
	modpackLabel: { id: 'app.ssh-servers.installation.modpack', defaultMessage: 'Modpack' },
})

const currentPlatform = computed(() => props.server.loader ?? 'vanilla')
const editingPlatform = ref(currentPlatform.value)
const editingGameVersion = ref(props.server.game_version ?? '')

const catalog = useInstallationCatalog(editingPlatform, editingGameVersion)

const working = ref(false)
const detecting = ref(false)
const busy = computed(() => working.value)

async function whileWorking<T>(task: () => Promise<T>) {
	working.value = true
	try {
		await task()
	} finally {
		working.value = false
	}
}

const busyMessage = computed(() => formatMessage(messages.installing))

const modpack = computed(() => props.server.modpack)
const modpackProjectId = computed(() => modpack.value?.project_id ?? null)

const projectQuery = useSshModpackProject(() => props.server)

function platformName(loader: string | null) {
	return loader ? formatLoaderLabel(loader) : formatMessage(messages.notSet)
}

/** Why a platform cannot be installed, or nothing when it can. */
function installTooltip(platform: string) {
	if (!platforms.value) return undefined
	const support = supportFor(platform)
	if (!support)
		return formatMessage(messages.unknownPlatform, { platform: formatLoaderLabel(platform) })
	const values = { platform: formatLoaderLabel(platform) }
	switch (support.unsupported) {
		case 'needs_installer':
			return formatMessage(messages.needsJava, values)
		case 'needs_build':
			return formatMessage(messages.needsBuild, values)
		case 'unknown':
			return formatMessage(messages.unknownPlatform, values)
		default:
			return undefined
	}
}

const currentSupport = computed(() => supportFor(props.server.loader ?? 'vanilla'))

async function runInstall(change: SshInstallationChange) {
	layout.value?.cancelEditing()
	await whileWorking(() => installServer(props.server, change))
}

function askInstall(platform: string, gameVersion: string, loaderVersionId: string | null) {
	installModal.value?.show({
		loader: platform,
		game_version: gameVersion,
		loader_version: loaderVersionId,
	})
}

async function detect(manual: boolean) {
	if (detecting.value) return
	detecting.value = true
	try {
		const found = await detectSshInstallation(props.server.id)
		if (found.loader || found.game_version || found.loader_version) {
			detectedModal.value?.show(found)
		} else if (manual) {
			addNotification({
				type: 'info',
				title: formatMessage(messages.detectNothing),
				text: formatMessage(messages.detectNothingText),
			})
		}
	} catch (error) {
		if (manual) {
			addNotification({
				type: 'error',
				title: formatMessage(messages.detectFailed),
				text: describeSshError(error, formatMessage),
			})
		}
	} finally {
		detecting.value = false
	}
}

async function acceptDetected(found: SshDetectedInstallation) {
	await saveInstallation(props.server, detectedInstallationChange(props.server, found))
}

function browseModpacks() {
	closeModal()
	void router.push({
		path: '/browse/modpack',
		query: {
			sid: toSshBrowseServerId(props.server.id),
			wid: SSH_BROWSE_WORLD_ID,
		},
	})
}

async function installFromFile() {
	const [path] = await pickLocalPaths('files', ['mrpack'])
	if (path) await modpackModal.value?.show({ type: 'file', path })
}

async function replaceModpackContent(source: SshModpackSource) {
	const linked = modpack.value
	if (!linked) return
	await whileWorking(() =>
		installModpack(props.server, linked.name, {
			source,
			replace: 'modpack',
			install_server: true,
		}),
	)
}

async function reinstallModpack() {
	const linked = modpack.value
	if (linked?.source === 'file') {
		await reinstallFromChosenFile()
	} else if (linked?.source !== 'file' && linked?.project_id && linked.version_id) {
		await replaceModpackContent({
			type: linked.source,
			project_id: linked.project_id,
			version_id: linked.version_id,
		})
	}
}

async function reinstallFromChosenFile() {
	const [path] = await pickLocalPaths('files', ['mrpack'])
	if (path) await replaceModpackContent({ type: 'file', path })
}

onMounted(() => {
	if (
		!props.server.loader &&
		!props.server.game_version &&
		props.server.capabilities?.sftp !== false
	) {
		void detect(false)
	}
})

provideInstallationSettings({
	closeSettings: closeModal,
	loading: computed(() => false),
	installationInfo: computed(() => {
		const rows = [
			{
				label: formatMessage(commonMessages.platformLabel),
				value: platformName(props.server.loader),
			},
			{
				label: formatMessage(commonMessages.gameVersionLabel),
				value: props.server.game_version ?? formatMessage(messages.notSet),
			},
		]
		if (props.server.loader && platformHasLoaderVersion(props.server.loader)) {
			rows.push({
				label: formatMessage(messages.loaderVersion, {
					loader: formatLoaderLabel(props.server.loader),
				}),
				value: props.server.loader_version ?? formatMessage(messages.notSet),
			})
		}
		return rows
	}),
	isLinked: computed(() => !!modpack.value),
	isBusy: busy,
	busyMessage,
	modpack: computed(() => {
		const linked = modpack.value
		if (!linked) return null
		return {
			iconUrl: projectQuery.data.value?.icon_url ?? undefined,
			title: projectQuery.data.value?.title ?? linked.name,
			link: linked.project_id
				? projectPagePath(linked.project_id, projectQuery.data.value?.slug ?? linked.project_id)
				: undefined,
			versionNumber: linked.version_number ?? undefined,
			filename: linked.source === 'file' ? (linked.file_name ?? undefined) : undefined,
		}
	}),
	currentPlatform,
	currentGameVersion: computed(() => props.server.game_version ?? ''),
	currentLoaderVersion: computed(() => props.server.loader_version ?? ''),
	availablePlatforms: SSH_PLATFORMS,
	editingPlatformRef: editingPlatform,
	editingGameVersionRef: editingGameVersion,
	platformHasLoaderVersion,
	editWarning: computed(() => formatMessage(messages.editWarning)),
	repairDisabled: computed(
		() => !currentSupport.value || currentSupport.value.unsupported !== null,
	),
	repairDisabledTooltip: computed(() => installTooltip(props.server.loader ?? 'vanilla')),

	resolveGameVersions: catalog.resolveGameVersions,
	resolveLoaderVersions: catalog.resolveLoaderVersions,
	resolveHasSnapshots: catalog.resolveHasSnapshots,
	onGameVersionHover: catalog.onGameVersionHover,

	async save(platform, gameVersion, loaderVersionId) {
		const saved = await saveInstallation(props.server, {
			loader: platform,
			game_version: gameVersion,
			loader_version: loaderVersionId,
		})
		if (!saved) throw new Error('The installation could not be saved')
	},

	async repair() {
		await runInstall({
			loader: props.server.loader ?? 'vanilla',
			game_version: props.server.game_version,
			loader_version: props.server.loader_version,
		})
	},

	reinstallModpack,
	swapModpack: reinstallFromChosenFile,
	unlinkModpack: () => whileWorking(() => unlinkModpack(props.server)),

	getCachedModpackVersions: () => null,

	async fetchModpackVersions() {
		try {
			if (isCurseForgeId(modpackProjectId.value)) {
				return await curseForgeVersionSource.getProjectVersions(modpackProjectId.value!)
			}
			return (await get_project_versions(
				modpackProjectId.value!,
				'must_revalidate',
			)) as Labrinth.Versions.v2.Version[]
		} catch (error) {
			addNotification({
				type: 'error',
				text: error instanceof Error ? error.message : formatMessage(messages.failedToLoadVersions),
			})
			throw error
		}
	},

	async getVersionChangelog(versionId) {
		if (isCurseForgeId(versionId)) return null
		try {
			return (await get_version(versionId, 'must_revalidate')) as Labrinth.Versions.v2.Version
		} catch {
			return null
		}
	},

	async onModpackVersionConfirm(version) {
		const linked = modpack.value
		if (!linked?.project_id || linked.source === 'file') return
		await replaceModpackContent({
			type: linked.source,
			project_id: linked.project_id,
			version_id: version.id,
		})
	},

	updaterModalProps: computed(() => ({
		isApp: true,
		currentVersionId: modpack.value?.version_id ?? '',
		projectIconUrl: projectQuery.data.value?.icon_url ?? undefined,
		projectName:
			projectQuery.data.value?.title ?? modpack.value?.name ?? formatMessage(messages.modpackLabel),
		currentGameVersion: props.server.game_version ?? '',
		currentLoader: props.server.loader ?? '',
	})),

	isServer: true,
	isApp: true,
	showModpackVersionActions: computed(
		() => modpack.value?.source === 'modrinth' || modpack.value?.source === 'curseforge',
	),
	isLocalFile: computed(() => modpack.value?.source === 'file'),
})

defineExpose({ cancelEditing: () => layout.value?.cancelEditing() })
</script>
