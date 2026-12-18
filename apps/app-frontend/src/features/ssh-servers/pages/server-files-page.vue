<template>
	<div class="flex flex-col gap-4">
		<SshConnectionProblem
			v-if="problem && serverPage.server.value"
			:server="serverPage.server.value"
			:error="problem"
			:retrying="directoryQuery.isFetching.value"
			@retry="refresh"
		/>
		<ReadyTransition v-else :pending="initialLoad">
			<template #skeleton>
				<FilePageSkeleton />
			</template>
			<div>
				<FilePageLayout :show-refresh-button="true" />
			</div>
		</ReadyTransition>
	</div>
</template>

<script setup lang="ts">
import { FilePageLayout, FilePageSkeleton, provideFileManager, ReadyTransition } from '@modrinth/ui'
import { computed, ref, watch } from 'vue'
import { useRoute } from 'vue-router'

import SshConnectionProblem from '../files/connection-problem.vue'
import { useSshFileManager } from '../files/use-ssh-file-manager'
import { useQueryConnectionProblem } from '../use-connection-problem'
import { injectSshServerPage } from './context'

const route = useRoute()
const serverPage = injectSshServerPage()

const serverId = computed(() => serverPage.server.value?.id ?? '')

const { context, directoryQuery, refresh } = useSshFileManager(
	serverId,
	() => serverPage.server.value?.remote_root ?? '/',
	() => serverPage.server.value?.name ?? '',
)
provideFileManager(context)

const requestedPath = computed(() => {
	const raw = route.query.path
	return typeof raw === 'string' && raw ? raw : null
})
watch(requestedPath, (path) => path && context.navigateTo(path), { immediate: true })

const requestedFile = computed(() => {
	const raw = route.query.editing
	return typeof raw === 'string' && raw ? raw : null
})
watch(
	requestedFile,
	(path) => path && context.startEditing({ name: path.split('/').pop() ?? path, path }),
	{ immediate: true },
)

const { problem } = useQueryConnectionProblem(directoryQuery, serverId)

const initialLoad = ref(true)
watch(
	directoryQuery.isLoading,
	(loading) => {
		if (!loading) initialLoad.value = false
	},
	{ immediate: true },
)

watch(
	() => serverPage.server.value?.modified,
	() => void refresh(),
)
</script>
