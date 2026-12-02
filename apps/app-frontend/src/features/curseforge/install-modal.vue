<template>
	<ContentInstallModal
		ref="modal"
		:instances="instances"
		:compatible-loaders="compatibleLoaders"
		:game-versions="gameVersions"
		:release-game-versions="releaseGameVersions"
		:loading="loading"
		:default-tab="defaultTab"
		:project-info="projectInfo"
		@install="installInto"
		@create-and-install="createAndInstall"
		@navigate="openInstance"
	/>
</template>

<script setup lang="ts">
import {
	type BrowseInstallContentType,
	type ContentInstallInstance,
	ContentInstallModal,
	type ContentInstallProjectInfo,
	getLatestMatchingInstallVersion,
	injectNotificationManager,
} from '@modrinth/ui'
import { computed, ref, useTemplateRef } from 'vue'
import { useRouter } from 'vue-router'

import {
	install_create_instance,
	installJobInstanceId,
	wait_for_install_job,
} from '@/helpers/install'
import { getInstanceIconUrl, list as listInstances } from '@/helpers/instance'
import { get_game_versions } from '@/helpers/tags'
import type { GameInstance, InstanceLoader } from '@/helpers/types'
import type { CurseForgeFile } from '@/platform/app-lib/curseforge/types'
import { injectAppEvents } from '@/providers/app-events'

import { toInstallVersion } from './adapters'
import { CURSEFORGE_LOADERS } from './search'
import { useCurseForgeInstance } from './use-curseforge-install'

export interface CurseForgeInstallRequest {
	projectId: string
	name: string
	iconUrl?: string | null
	contentType: BrowseInstallContentType
	/** The address of the project on CurseForge, shown as its link. */
	websiteUrl?: string
	files: CurseForgeFile[]
}

const emit = defineEmits<{
	installed: [projectId: string]
}>()

const { handleError } = injectNotificationManager()
const router = useRouter()
const appEvents = injectAppEvents()
const { installIntoInstance } = useCurseForgeInstance()

const modal = useTemplateRef<InstanceType<typeof ContentInstallModal>>('modal')
const request = ref<CurseForgeInstallRequest | null>(null)
const instances = ref<ContentInstallInstance[]>([])
const instanceMap = ref<Record<string, GameInstance>>({})
const loading = ref(false)
const defaultTab = ref<'existing' | 'new'>('existing')
const releaseGameVersions = ref<Set<string>>(new Set())
const gameVersions = ref<string[]>([])

const versions = computed(() => request.value?.files.map(toInstallVersion) ?? [])
const compatibleLoaders = computed(() => {
	const loaders = new Set<string>()
	for (const version of versions.value) {
		for (const loader of version.loaders) {
			if (CURSEFORGE_LOADERS.includes(loader)) loaders.add(loader)
			else if (loader === 'datapack' || loader === 'minecraft') loaders.add('vanilla')
		}
	}
	return [...loaders]
})
const projectInfo = computed<ContentInstallProjectInfo | null>(() =>
	request.value
		? {
				title: request.value.name,
				iconUrl: request.value.iconUrl,
				link: request.value.websiteUrl ?? '',
			}
		: null,
)

function loaderFilter(loader: string) {
	const type = request.value?.contentType
	if (type === 'resourcepack' || type === 'shader') return undefined
	if (type === 'datapack') return ['datapack']
	return loader === 'vanilla' ? undefined : [loader]
}

function pickVersion(instance: Pick<GameInstance, 'game_version' | 'loader' | 'update_channel'>) {
	return getLatestMatchingInstallVersion(
		versions.value,
		{ gameVersions: [instance.game_version], loaders: loaderFilter(instance.loader) },
		instance.update_channel,
	)
}

async function show(next: CurseForgeInstallRequest) {
	request.value = next
	instances.value = []
	loading.value = true
	defaultTab.value = 'existing'
	const available = new Set(next.files.flatMap((file) => file.game_versions))
	gameVersions.value = [...available]
	releaseGameVersions.value = new Set(available)
	modal.value?.show()

	try {
		const [candidates, allGameVersions] = await Promise.all([
			listInstances(),
			get_game_versions().catch(() => []),
		])
		const ordered: string[] = []
		const releases = new Set<string>()
		for (const gameVersion of allGameVersions) {
			if (available.has(gameVersion.version)) {
				ordered.push(gameVersion.version)
				if (gameVersion.version_type === 'release') releases.add(gameVersion.version)
			}
		}
		gameVersions.value = ordered
		releaseGameVersions.value = releases

		const map: Record<string, GameInstance> = {}
		instances.value = candidates.map((instance) => {
			map[instance.id] = instance
			return {
				id: instance.id,
				name: instance.name,
				iconUrl: getInstanceIconUrl(instance.icon_path),
				installed: false,
				compatible: !!pickVersion(instance),
				installing: false,
			}
		})
		instanceMap.value = map
		if (!instances.value.some((instance) => instance.compatible)) defaultTab.value = 'new'
	} catch (error) {
		handleError(error as Error)
	} finally {
		loading.value = false
	}
}

async function installInto(target: ContentInstallInstance) {
	const instance = instanceMap.value[target.id]
	const current = request.value
	const listed = instances.value.find((item) => item.id === target.id)
	if (!instance || !current) return
	const version = pickVersion(instance)
	if (!version) return
	if (listed) listed.installing = true
	try {
		const succeeded = await installIntoInstance(
			instance.id,
			current.projectId,
			version.id,
			current.contentType,
		)
		if (listed) {
			listed.installing = false
			listed.installed = succeeded
		}
		if (succeeded) emit('installed', current.projectId)
	} catch (error) {
		if (listed) listed.installing = false
		handleError(error as Error)
	}
}

async function createAndInstall(data: {
	name: string
	iconPath: string | null
	loader: string
	gameVersion: string
}) {
	const current = request.value
	if (!current) return
	const version = getLatestMatchingInstallVersion(
		versions.value,
		{ gameVersions: [data.gameVersion], loaders: loaderFilter(data.loader) },
		'alpha',
	)
	try {
		const job = await install_create_instance({
			name: data.name,
			gameVersion: data.gameVersion,
			loader: data.loader as InstanceLoader,
			loaderVersion: 'latest',
			iconPath: data.iconPath,
		})
		const instanceId = installJobInstanceId(job)
		if (!instanceId) return
		await wait_for_install_job(appEvents, job.job_id)
		void installIntoInstance(
			instanceId,
			current.projectId,
			version?.id ?? null,
			current.contentType,
		)
		await router.push(`/instance/${encodeURIComponent(instanceId)}`)
		modal.value?.hide()
		emit('installed', current.projectId)
	} catch (error) {
		handleError(error as Error)
	}
}

function openInstance(target: ContentInstallInstance) {
	modal.value?.hide()
	void router.push(`/instance/${encodeURIComponent(target.id)}`)
}

defineExpose({ show })
</script>
