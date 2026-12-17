<template>
	<SmartClickable class="w-full project-card-container">
		<template v-if="link" #clickable>
			<AutoLink
				:to="link"
				class="rounded-xl no-outline no-click-animation custom-focus-indicator"
				@mouseenter="$emit('mouseenter')"
				@mouseleave="$emit('mouseleave')"
			></AutoLink>
		</template>
		<div :class="baseCardStyle">
			<div
				class="project-card-media ease-brightness"
				:class="{ 'project-card-media--pixelated': pixelated }"
			>
				<img
					v-if="mediaSrc && !mediaFailed"
					:src="mediaSrc"
					alt=""
					@load="onMediaLoad"
					@error="mediaFailed = true"
				/>
				<BoxIcon v-else class="project-card-media__placeholder" aria-hidden="true" />
			</div>
			<div class="project-card-body" :class="{ 'project-card-body--actions': !!$slots.actions }">
				<div class="project-card-text">
					<div class="project-card-title-row">
						<ProjectCardTitle :title="title" />
						<ProjectCardAuthor v-if="author" :author="author" />
						<ProjectStatusBadge v-if="status" :status="status" class="shrink-0" />
					</div>
					<div class="project-card-summary line-clamp-2 break-words text-secondary">
						{{ summary }}
					</div>
				</div>
				<div
					v-if="!!$slots.actions"
					class="project-card-actions smart-clickable:allow-pointer-events"
				>
					<slot name="actions" />
				</div>
				<div class="project-card-footer">
					<div class="project-card-tags">
						<template v-if="isServerProject">
							<ServerOnlinePlayers
								v-if="serverOnlinePlayers !== undefined"
								:online="serverOnlinePlayers"
								:status-online="serverStatusOnline"
								:hide-label="true"
							/>
							<ServerRecentPlays
								v-if="serverRecentPlays !== undefined"
								:recent-plays="serverRecentPlays"
								:hide-label="true"
							/>
							<ServerPing v-if="serverPing && serverStatusOnline" :ping="serverPing" />
							<ServerRegion
								v-if="serverRegion"
								:region="serverRegion"
								class="smart-clickable:allow-pointer-events"
							/>
						</template>
						<ProjectCardEnvironment v-if="environment" :environment="environment" />
						<ProjectCardTags
							v-if="tags"
							:tags="tags"
							:extra-tags="layout === 'list' ? extraTags : undefined"
							:exclude-loaders="excludeLoaders"
							:deprioritized-tags="deprioritizedTags"
							:max-tags="visibleTagCount"
						/>
						<ServerModpackContent
							v-if="serverModpackContent"
							:name="serverModpackContent.name"
							:icon="serverModpackContent.icon"
							:onclick="serverModpackContent.onclick"
							:show-custom-modpack-tooltip="serverModpackContent.showCustomModpackTooltip"
							class="min-w-0 !shrink text-primary"
						/>
					</div>
					<div
						v-if="downloads !== undefined || followers !== undefined || showDate"
						class="project-card-stats"
					>
						<ProjectCardStats :downloads="downloads" :followers="followers" />
						<ProjectCardDate
							v-if="showDate && autoDisplayDate && date"
							:type="autoDisplayDate"
							:date="date"
						/>
					</div>
				</div>
			</div>
		</div>
	</SmartClickable>
</template>

<script setup lang="ts">
import './project-card-layout.css'

import { BoxIcon } from '@modrinth/assets'
import type { ProjectStatus } from '@modrinth/utils'
import dayjs from 'dayjs'
import { computed, ref, useSlots, watch } from 'vue'
import type { RouteLocationRaw } from 'vue-router'

import { AutoLink } from '../../base'
import { SmartClickable } from '../../base/index.ts'
import ProjectStatusBadge from '../ProjectStatusBadge.vue'
import ServerModpackContent from '../server/ServerModpackContent.vue'
import ServerOnlinePlayers from '../server/ServerOnlinePlayers.vue'
import ServerPing from '../server/ServerPing.vue'
import ServerRecentPlays from '../server/ServerRecentPlays.vue'
import ServerRegion from '../server/ServerRegion.vue'
import ProjectCardAuthor from './ProjectCardAuthor.vue'
import ProjectCardDate from './ProjectCardDate.vue'
import ProjectCardEnvironment, {
	type ProjectCardEnvironmentValue,
} from './ProjectCardEnvironment.vue'
import ProjectCardStats from './ProjectCardStats.vue'
import ProjectCardTags from './ProjectCardTags.vue'
import ProjectCardTitle from './ProjectCardTitle.vue'

defineEmits<{
	mouseenter: []
	mouseleave: []
}>()

const props = defineProps<{
	layout: 'list' | 'grid'
	link?: string | RouteLocationRaw | (() => void)
	iconUrl?: string
	title: string
	author?: {
		name: string
		link?: string
	}
	summary?: string
	tags?: string[]
	allTags?: string[]
	deprioritizedTags?: string[]
	excludeLoaders?: boolean
	downloads?: number
	followers?: number
	dateUpdated?: string
	datePublished?: string
	displayedDate?: 'updated' | 'published'
	serverRegion?: string
	serverOnlinePlayers?: number
	serverStatusOnline?: boolean
	serverRecentPlays?: number
	serverPing?: number
	serverModpackContent?: {
		name: string
		icon?: string
		onclick?: () => void
		showCustomModpackTooltip?: boolean
	}
	isServerProject?: boolean
	banner?: string
	color?: string | number
	environment?: ProjectCardEnvironmentValue
	status?: ProjectStatus
	maxTags?: number
}>()

const slots = useSlots()

const baseCardStyle =
	'project-card-surface transition-all smart-clickable:outline-on-focus smart-clickable:highlight-on-hover'

const updatedDate = computed(() =>
	props.dateUpdated ? dayjs(props.dateUpdated).toDate() : undefined,
)
const publishedDate = computed(() =>
	props.datePublished ? dayjs(props.datePublished).toDate() : undefined,
)

const autoDisplayDate = computed(() => {
	if (props.displayedDate) {
		return props.displayedDate
	} else if (props.dateUpdated) {
		return 'updated'
	} else if (props.datePublished) {
		return 'published'
	} else {
		return undefined
	}
})

const date = computed(() => {
	if (autoDisplayDate.value === 'updated') {
		return updatedDate.value
	} else if (autoDisplayDate.value === 'published') {
		return publishedDate.value
	}
	return undefined
})

const extraTags = computed(() => props.allTags?.filter((tag) => !props.tags?.includes(tag)))

const mediaSrc = computed(() => props.iconUrl || props.banner || undefined)
const mediaFailed = ref(false)
const pixelated = ref(false)

const showDate = computed(() => props.layout === 'list' && !!date.value && !!autoDisplayDate.value)

const visibleTagCount = computed(
	() =>
		(props.maxTags || (props.layout === 'grid' ? 2 : slots.actions ? 4 : 5)) +
		(props.environment ? 0 : 1),
)

watch(mediaSrc, () => {
	mediaFailed.value = false
	pixelated.value = false
})

function onMediaLoad(event: Event) {
	const image = event.target as HTMLImageElement
	pixelated.value = image.naturalWidth > 0 && image.naturalWidth < 32
}
</script>
<style scoped>
.no-outline {
	outline: none;
}

:deep(.project-card-container) {
	container-type: inline-size;
}
</style>
