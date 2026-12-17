<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header)"
		max-width="30rem"
		:on-hide="() => backupCreator?.cancelBackup()"
	>
		<div v-if="pack" class="flex w-[28rem] max-w-full flex-col gap-4">
			<div class="flex items-center gap-3">
				<Avatar :src="pack.iconUrl" :alt="pack.name" size="3.5rem" no-shadow raised />
				<div class="flex min-w-0 flex-col">
					<span class="truncate text-lg font-semibold text-contrast">{{ pack.name }}</span>
					<span v-if="pack.versionNumber" class="text-secondary">{{ pack.versionNumber }}</span>
				</div>
			</div>
			<ul class="m-0 flex list-none flex-col gap-1.5 p-0">
				<li v-if="madeFor">{{ madeFor }}</li>
				<li v-if="contentSummary">{{ contentSummary }}</li>
				<li v-if="serverRuns" class="text-secondary">{{ serverRuns }}</li>
			</ul>
			<Checkbox
				v-model="installServer"
				v-tooltip="installServerTooltip"
				:disabled="!canInstallServer"
				:label="formatMessage(messages.installServer, { platform: pack.platform })"
			/>
			<InlineBackupCreator
				ref="backupCreator"
				:backup-name="formatMessage(messages.backupName, { name: pack.name })"
				@update:buttons-disabled="buttonsDisabled = $event"
			/>
		</div>
		<div v-else class="flex w-[28rem] max-w-full justify-center py-8">
			<SpinnerIcon class="size-8 animate-spin text-secondary" />
		</div>
		<template #actions>
			<div class="flex items-center justify-end gap-2">
				<Button type="outlined" @click="modal?.hide()">
					<XIcon />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button
					type="colored"
					:color="existingCount ? 'red' : 'brand'"
					:disabled="!pack || existingCount === null || buttonsDisabled"
					@click="confirm"
				>
					<DownloadIcon />
					{{ formatMessage(messages.installButton) }}
				</Button>
			</div>
		</template>
	</NewModal>
	<ConfirmModal
		ref="replaceModal"
		:title="formatMessage(messages.replaceTitle)"
		:description="
			formatMessage(messages.replaceDescription, {
				count: existingCount ?? 0,
				server: server?.name ?? '',
				name: pack?.name ?? '',
			})
		"
		:proceed-label="formatMessage(messages.replaceProceed)"
		:markdown="false"
		danger
		@proceed="install"
	/>
</template>

<script setup lang="ts">
import type { Labrinth } from '@modrinth/api-client'
import { DownloadIcon, SpinnerIcon, XIcon } from '@modrinth/assets'
import {
	Avatar,
	Button,
	Checkbox,
	commonMessages,
	ConfirmModal,
	defineMessages,
	injectNotificationManager,
	InlineBackupCreator,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, ref, toRef } from 'vue'

import { curseforgeFilesQueryOptions } from '@/features/curseforge/queries'
import { get_version } from '@/helpers/cache'
import { listSshContent, previewSshPack } from '@/platform/app-lib/ssh-content/commands'
import type { SshModpackSource } from '@/platform/app-lib/ssh-content/types'

import { provideSshInlineBackup } from '../backups/provide-ssh-inline-backup'
import { type ContentCounts, summarizeContentCounts } from '../content/summarize-content-counts'
import { describeSshError } from '../error-messages'
import { SSH_MOD_LOADERS } from '../installation/platforms'
import { platformLabel, useSshInstallPlatforms } from '../installation/use-ssh-install'
import { sshServerQueryOptions } from '../queries'
import { useSshModpackInstall } from './use-ssh-modpack-install'

/** A modpack to set a server up from: one on Modrinth or CurseForge, or a pack on this computer. */
export type SshModpackTarget =
	| { type: 'modrinth'; projectId: string; versionId: string; name: string; iconUrl?: string }
	| { type: 'curseforge'; projectId: string; versionId: string; name: string; iconUrl?: string }
	| { type: 'file'; path: string }

interface PackDetails extends ContentCounts {
	name: string
	iconUrl?: string
	versionNumber?: string
	loader: string | null
	gameVersion: string | null
	platform: string
	source: SshModpackSource
}

const NO_CONTENT: ContentCounts = {
	mods: 0,
	plugins: 0,
	datapacks: 0,
	resourcepacks: 0,
	shaders: 0,
}

const props = defineProps<{
	serverId: string | null
}>()

const emit = defineEmits<{
	installed: []
}>()

const { formatMessage } = useVIntl()
const queryClient = useQueryClient()
const { addNotification } = injectNotificationManager()
const { installModpack } = useSshModpackInstall()
const { supportFor } = useSshInstallPlatforms()

provideSshInlineBackup(toRef(() => props.serverId ?? ''))

const serverQuery = useQuery(
	computed(() => ({
		...sshServerQueryOptions(props.serverId ?? ''),
		enabled: !!props.serverId,
	})),
)
const server = computed(() => serverQuery.data.value ?? undefined)

const messages = defineMessages({
	header: { id: 'app.ssh-servers.install-modpack.header', defaultMessage: 'Install modpack' },
	installButton: {
		id: 'app.ssh-servers.install-modpack.install-button',
		defaultMessage: 'Install',
	},
	readFailed: {
		id: 'app.ssh-servers.install-modpack.read-failed',
		defaultMessage: 'This modpack could not be read',
	},
	madeFor: {
		id: 'app.ssh-servers.install-modpack.made-for',
		defaultMessage: 'Made for {platform}',
	},
	serverRuns: {
		id: 'app.ssh-servers.install-modpack.server-runs',
		defaultMessage: 'This server runs {platform} now',
	},
	installServer: {
		id: 'app.ssh-servers.install-modpack.install-server',
		defaultMessage: 'Install {platform} on the server',
	},
	installServerNeedsJava: {
		id: 'app.ssh-servers.install-modpack.install-server-needs-java',
		defaultMessage:
			'This loader is installed by running its installer with Java on the server, which Monolith cannot do. The modpack is still installed, and you install the loader on your host.',
	},
	installServerNeedsBuild: {
		id: 'app.ssh-servers.install-modpack.install-server-needs-build',
		defaultMessage:
			'This server software has no download that can be put on the server. Install it on your host.',
	},
	installServerNotOffered: {
		id: 'app.ssh-servers.install-modpack.install-server-not-offered',
		defaultMessage: 'Monolith does not install this server software. Install it on your host.',
	},
	installServerUnknown: {
		id: 'app.ssh-servers.install-modpack.install-server-unknown',
		defaultMessage: 'This modpack does not name a loader that can be installed from here.',
	},
	backupName: {
		id: 'app.ssh-servers.install-modpack.backup-name',
		defaultMessage: 'Before installing {name}',
	},
	replaceTitle: {
		id: 'app.ssh-servers.install-modpack.replace-title',
		defaultMessage: 'Replace content?',
	},
	replaceDescription: {
		id: 'app.ssh-servers.install-modpack.replace-description',
		defaultMessage:
			'{count, plural, one {# piece of content} other {# pieces of content}} on {server} will be deleted and replaced with the content of {name}. Worlds and other files are not deleted.',
	},
	replaceProceed: {
		id: 'app.ssh-servers.install-modpack.replace-proceed',
		defaultMessage: 'Replace content',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const replaceModal = ref<InstanceType<typeof ConfirmModal>>()
const backupCreator = ref<InstanceType<typeof InlineBackupCreator>>()
const buttonsDisabled = ref(false)
const pack = ref<PackDetails>()
const existingCount = ref<number | null>(null)
const installServer = ref(true)

const support = computed(() => supportFor(pack.value?.loader ?? 'vanilla'))
const canInstallServer = computed(() => !!support.value && support.value.unsupported === null)
const installServerTooltip = computed(() => {
	switch (support.value?.unsupported) {
		case 'needs_installer':
			return formatMessage(messages.installServerNeedsJava)
		case 'needs_build':
			return formatMessage(messages.installServerNeedsBuild)
		case 'not_offered':
			return formatMessage(messages.installServerNotOffered)
		case 'unknown':
			return formatMessage(messages.installServerUnknown)
		default:
			return undefined
	}
})

const madeFor = computed(() =>
	pack.value?.platform ? formatMessage(messages.madeFor, { platform: pack.value.platform }) : '',
)

const contentSummary = computed(() =>
	pack.value ? summarizeContentCounts(pack.value, formatMessage) : '',
)

const serverRuns = computed(() => {
	const current = server.value
	const value = pack.value
	if (!current || !value) return ''
	const differs =
		(!!value.gameVersion && value.gameVersion !== current.game_version) ||
		(!!value.loader && value.loader !== current.loader)
	return differs && (current.loader || current.game_version)
		? formatMessage(messages.serverRuns, {
				platform: platformLabel(current.loader, current.game_version),
			})
		: ''
})

function remotePack(
	target: Exclude<SshModpackTarget, { type: 'file' }>,
	version: { versionNumber: string; loaders: string[]; gameVersions: string[] } | undefined,
): PackDetails {
	const loader = SSH_MOD_LOADERS.find((name) => version?.loaders.includes(name)) ?? null
	const gameVersion = version?.gameVersions[0] ?? null
	return {
		name: target.name,
		iconUrl: target.iconUrl,
		versionNumber: version?.versionNumber,
		loader,
		gameVersion,
		platform: platformLabel(loader ?? 'vanilla', gameVersion),
		source: { type: target.type, project_id: target.projectId, version_id: target.versionId },
		...NO_CONTENT,
	}
}

async function describe(target: SshModpackTarget): Promise<PackDetails> {
	if (target.type === 'file') {
		const preview = await previewSshPack(target.path)
		return {
			name: preview.name,
			versionNumber: preview.version_id,
			loader: preview.loader ?? 'vanilla',
			gameVersion: preview.game_version,
			platform: platformLabel(preview.loader ?? 'vanilla', preview.game_version),
			source: { type: 'file', path: target.path },
			mods: preview.mods,
			plugins: preview.plugins,
			datapacks: preview.datapacks,
			resourcepacks: preview.resourcepacks,
			shaders: preview.shaders,
		}
	}
	if (target.type === 'curseforge') {
		const files = await queryClient.fetchQuery(curseforgeFilesQueryOptions(target.projectId))
		const file = files.find((candidate) => candidate.id === target.versionId)
		return remotePack(
			target,
			file && {
				versionNumber: file.name,
				loaders: file.loaders,
				gameVersions: file.game_versions,
			},
		)
	}
	const version = (await get_version(
		target.versionId,
		'must_revalidate',
	)) as Labrinth.Versions.v2.Version | null
	return remotePack(
		target,
		version && {
			versionNumber: version.version_number,
			loaders: version.loaders,
			gameVersions: version.game_versions,
		},
	)
}

async function countExisting(serverId: string) {
	try {
		const content = await listSshContent(serverId, 'local', crypto.randomUUID(), () => undefined)
		return content.items.length
	} catch {
		return 0
	}
}

/** Reads what is in the modpack and what the server holds, then asks to install it. */
async function show(target: SshModpackTarget) {
	if (!props.serverId) return
	pack.value = undefined
	existingCount.value = null
	buttonsDisabled.value = false
	modal.value?.show()
	try {
		const [details, count] = await Promise.all([describe(target), countExisting(props.serverId)])
		pack.value = details
		existingCount.value = count
		installServer.value = true
	} catch (error) {
		modal.value?.hide()
		addNotification({
			type: 'error',
			title: formatMessage(messages.readFailed),
			text: describeSshError(error, formatMessage),
		})
	}
}

function confirm() {
	if (existingCount.value) {
		replaceModal.value?.show()
		return
	}
	void install()
}

async function install() {
	const details = pack.value
	const current = server.value
	if (!details || !current) return
	modal.value?.hide()
	const report = await installModpack(current, details.name, {
		source: details.source,
		replace: existingCount.value ? 'all' : 'keep',
		install_server: installServer.value && canInstallServer.value,
	})
	if (report) emit('installed')
}

defineExpose({ show })
</script>
