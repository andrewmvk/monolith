<script setup lang="ts">
import '@/components/ui/instance-card.css'

import {
	EyeIcon,
	FolderOpenIcon,
	MoreVerticalIcon,
	PlayIcon,
	SparklesIcon,
	SpinnerIcon,
	StopCircleIcon,
} from '@modrinth/assets'
import {
	Avatar,
	BulletDivider,
	Button,
	type ButtonMenuOption,
	commonMessages,
	ContextMenu,
	defineMessages,
	injectNotificationManager,
	SmartClickable,
	TagItem,
	TeleportOverflowMenu,
	useFormatDateTime,
	useRelativeTime,
	useVIntl,
} from '@modrinth/ui'
import { capitalizeString } from '@modrinth/utils/utils'
import type { Dayjs } from 'dayjs'
import { computed, onMounted, ref, useTemplateRef } from 'vue'
import { useRouter } from 'vue-router'

import { useAppEvent } from '@/composables/use-app-event'
import { handleSevereError } from '@/composables/use-error.js'
import { injectServerInvites } from '@/features/server-invites/context'
import { getInstanceIconUrl, kill, run } from '@/helpers/instance'
import { get_by_instance_id } from '@/helpers/process'
import type { GameInstance } from '@/helpers/types'
import { showInstanceInFolder } from '@/helpers/utils'
import { injectServerInstall } from '@/providers/server-install'

const { handleError } = injectNotificationManager()
const serverInvites = injectServerInvites()
const { playServerProject } = injectServerInstall()
const { formatMessage } = useVIntl()
const formatRelativeTime = useRelativeTime()
const formatDateTime = useFormatDateTime({
	timeStyle: 'short',
	dateStyle: 'long',
})

const router = useRouter()

const emit = defineEmits<{
	(e: 'play' | 'stop'): void
}>()

const props = defineProps<{
	instance: GameInstance
	last_played: Dayjs
	newlyAdded?: boolean
}>()

const messages = defineMessages({
	newInstance: {
		id: 'app.home.jump-back-in.new-instance',
		defaultMessage: 'New instance',
	},
	neverPlayed: {
		id: 'app.home.jump-back-in.never-played',
		defaultMessage: 'Never played',
	},
	lockedTooltip: {
		id: 'app.home.jump-back-in.instance-locked',
		defaultMessage: 'This instance has been locked',
	},
	alreadyOpenTooltip: {
		id: 'app.home.jump-back-in.instance-open',
		defaultMessage: 'Instance is already open',
	},
	moreOptions: {
		id: 'app.home.jump-back-in.more-options',
		defaultMessage: 'More options',
	},
	viewInstance: {
		id: 'app.home.jump-back-in.view-instance',
		defaultMessage: 'View instance',
	},
	instanceActions: {
		id: 'app.home.jump-back-in.actions.label',
		defaultMessage: 'Instance actions',
	},
})

const instanceIcon = computed(() => props.instance.icon_path)

const loader = computed(() => {
	if (props.instance.loader === 'vanilla') {
		return 'Minecraft'
	} else if (props.instance.loader === 'neoforge') {
		return 'NeoForge'
	} else {
		return capitalizeString(props.instance.loader)
	}
})

const loading = ref(false)
const playing = ref(false)
const installing = computed(() => props.instance.install_stage.includes('installing'))

const play = async (event: MouseEvent) => {
	event?.stopPropagation()
	if (playDisabled.value) return
	loading.value = true
	const instance = props.instance
	const serverProjectId =
		instance.link?.type === 'server_project' || instance.link?.type === 'server_project_modpack'
			? (instance.link.project_id ?? instance.link.server_project_id)
			: undefined
	try {
		if (serverProjectId) {
			await playServerProject(serverProjectId)
			const processes = await get_by_instance_id(instance.id)
			if (processes.length > 0) emit('play')
		} else {
			await serverInvites.playInstance(instance.id, () => run(instance.id))
			emit('play')
		}
	} catch (err) {
		handleSevereError(err, { instanceId: instance.id })
	} finally {
		loading.value = false
	}
}

const stop = async (event: MouseEvent) => {
	event?.stopPropagation()
	loading.value = true
	await kill(props.instance.id).catch(handleError)
	emit('stop')
	loading.value = false
}

useAppEvent('process', async () => {
	await checkProcess()
})

const checkProcess = async () => {
	const runningProcesses = await get_by_instance_id(props.instance.id).catch(handleError)

	playing.value = runningProcesses.length > 0
}

onMounted(() => {
	checkProcess()
})

const cardOptions = useTemplateRef('cardOptions')
const showStop = computed(() => playing.value && !loading.value)
const playDisabled = computed(
	() => props.instance.quarantined || playing.value || loading.value || installing.value,
)

const seeInstance = async () => {
	if (installing.value) return
	await router.push(`/instance/${encodeURIComponent(props.instance.id)}`)
}

const overflowOptions = computed((): ButtonMenuOption[] => [
	{
		id: 'open-instance',
		label: formatMessage(messages.viewInstance),
		icon: EyeIcon,
		shown: !!props.instance.id,
		disabled: installing.value,
		action: seeInstance,
	},
	{
		id: 'open-folder',
		label: formatMessage(commonMessages.openFolderButton),
		icon: FolderOpenIcon,
		action: () => showInstanceInFolder(props.instance.id),
	},
])

const contextMenuOptions = computed((): ButtonMenuOption[] => [
	showStop.value
		? {
				id: 'stop',
				label: formatMessage(commonMessages.stopButton),
				icon: StopCircleIcon,
				tone: 'red',
				action: (event) => stop(event),
			}
		: {
				id: 'play',
				label: formatMessage(
					installing.value ? commonMessages.installingLabel : commonMessages.playButton,
				),
				icon: installing.value ? SpinnerIcon : PlayIcon,
				tone: 'brand',
				disabled: playDisabled.value,
				tooltip: props.instance.quarantined
					? formatMessage(messages.lockedTooltip)
					: playing.value
						? formatMessage(messages.alreadyOpenTooltip)
						: undefined,
				action: (event) => play(event),
			},
	{ type: 'divider' },
	...overflowOptions.value,
])

function openContextMenu(event: MouseEvent) {
	cardOptions.value?.open(event, contextMenuOptions.value)
}
</script>
<template>
	<div @contextmenu.prevent.stop="openContextMenu">
		<SmartClickable class="[--active-scale:0.99]">
			<template v-if="!installing" #clickable>
				<router-link
					class="no-click-animation"
					:to="`/instance/${encodeURIComponent(instance.id)}`"
				/>
			</template>
			<div
				class="instance-card instance-row-card clickable-card group/card smart-clickable:highlight-on-hover transition-[filter] ease-out [--hover-brightness:1.1]"
				:class="{ 'outline-dashed outline-1 -outline-offset-1 outline-surface-5': newlyAdded }"
			>
				<Avatar
					:src="getInstanceIconUrl(instanceIcon)"
					:tint-by="instance.id"
					no-shadow
					class="instance-card-icon"
					size="5rem"
				/>
				<div class="col-span-2 flex min-w-0 flex-col justify-center gap-1 overflow-hidden">
					<div class="flex min-w-0 items-center gap-1.5">
						<div class="min-w-0 truncate font-display text-base font-semibold text-contrast">
							{{ instance.name }}
						</div>
						<TagItem
							v-if="newlyAdded"
							class="shrink-0 !rounded-md !bg-bg-green !px-2 !font-medium !text-green"
						>
							<SparklesIcon aria-hidden="true" />
							{{ formatMessage(messages.newInstance) }}
						</TagItem>
					</div>
					<div class="flex min-w-0 items-center gap-1.5 text-sm text-secondary">
						<span class="min-w-0 truncate text-secondary">
							{{ loader }}
							{{ instance.game_version }}
						</span>
						<BulletDivider class="shrink-0" />
						<div
							v-tooltip="!newlyAdded ? formatDateTime(last_played.toDate()) : null"
							class="min-w-0 truncate"
							:class="{
								'cursor-help smart-clickable:allow-pointer-events': !newlyAdded,
							}"
						>
							<template v-if="newlyAdded">
								{{ formatMessage(messages.neverPlayed) }}
							</template>
							<template v-else-if="last_played">
								{{ formatRelativeTime(last_played.toISOString?.()) }}
							</template>
							<template v-else>{{ formatMessage(messages.neverPlayed) }}</template>
						</div>
					</div>
				</div>
				<div data-no-card-click class="flex gap-1 justify-end smart-clickable:allow-pointer-events">
					<Button v-if="showStop" type="colored" color="red" @click="stop">
						<StopCircleIcon aria-hidden="true" />
						{{ formatMessage(commonMessages.stopButton) }}
					</Button>
					<Button
						v-else
						v-tooltip="
							instance.quarantined
								? formatMessage(messages.lockedTooltip)
								: playing
									? formatMessage(messages.alreadyOpenTooltip)
									: null
						"
						:disabled="playDisabled"
						type="colored"
						color="brand"
						@click="play"
					>
						<SpinnerIcon v-if="loading || installing" class="animate-spin" />
						<PlayIcon v-else aria-hidden="true" />
						{{
							formatMessage(installing ? commonMessages.installingLabel : commonMessages.playButton)
						}}
					</Button>
					<TeleportOverflowMenu
						type="quiet"
						:label="formatMessage(messages.moreOptions)"
						:options="overflowOptions"
					>
						<MoreVerticalIcon aria-hidden="true" />
					</TeleportOverflowMenu>
				</div>
			</div>
		</SmartClickable>
		<ContextMenu ref="cardOptions" :label="formatMessage(messages.instanceActions)" />
	</div>
</template>
<style scoped>
.clickable-card:has([data-no-card-click]:hover) {
	--hover-brightness: 1;
}
</style>
