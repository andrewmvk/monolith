<script setup lang="ts">
import '@/components/ui/instance-card.css'

import { Avatar, truncatedTooltip } from '@modrinth/ui'
import { computed, ref } from 'vue'

import { useAppSettings } from '@/composables/use-app-settings.ts'
import { useImageThumbnail } from '@/composables/use-image-thumbnail'
import type { LibraryInstance } from '@/features/library/library-instance'
import { getInstanceIconUrl } from '@/helpers/instance'

const props = withDefaults(
	defineProps<{
		instance: LibraryInstance
		selected?: boolean
		dimmed?: boolean
	}>(),
	{
		selected: false,
		dimmed: false,
	},
)

const localIcon = computed(() => {
	const path = props.instance.icon_path
	return path && !/^https?:/.test(path) && !path.toLowerCase().endsWith('.svg') ? path : undefined
})
const appSettings = useAppSettings()
const compactMode = computed(() => appSettings.compactInstanceCards)
const thumbnail = useImageThumbnail(
	localIcon,
	() => (compactMode.value ? 128 : 384),
	() => ('modified' in props.instance ? String(props.instance.modified) : ''),
)
const iconSrc = computed(() =>
	localIcon.value ? thumbnail.value : getInstanceIconUrl(props.instance.icon_path),
)

const nameRef = ref<HTMLElement | null>(null)
const versionRef = ref<HTMLElement | null>(null)
</script>

<template>
	<div
		class="instance-card flex w-full min-w-0 select-none text-left transition-[background-color,box-shadow]"
		:class="[
			compactMode ? 'h-16 flex-row items-stretch' : 'h-full flex-col',
			{ '!bg-surface-3': selected },
		]"
	>
		<div
			class="relative shrink-0 overflow-hidden"
			:class="[
				compactMode ? 'aspect-square h-full' : 'aspect-square w-full',
				{ 'bg-surface-1': dimmed },
			]"
		>
			<Avatar
				class="instance-card-icon pointer-events-none"
				:class="{ 'opacity-25': dimmed }"
				size="100%"
				:src="iconSrc"
				cache-icon
				loading="lazy"
				:tint-by="instance.id"
				alt=""
				no-shadow
			/>
			<slot name="icon-overlay" :compact="compactMode" />
			<slot name="loading" :compact="compactMode" />
			<div
				class="absolute z-[1] flex items-center justify-center"
				:class="compactMode ? 'inset-0' : 'bottom-1.5 right-1.5 size-12'"
			>
				<slot name="leading" :compact="compactMode" />
			</div>
		</div>
		<div
			class="flex min-w-0 flex-1 flex-col justify-center gap-1 overflow-hidden"
			:class="compactMode ? 'pl-3 pr-10' : 'p-3'"
		>
			<p
				ref="nameRef"
				v-tooltip="truncatedTooltip(nameRef, instance.name)"
				class="m-0 w-full truncate font-display text-base font-semibold leading-5 text-contrast"
			>
				{{ instance.name }}
			</p>
			<p
				ref="versionRef"
				v-tooltip="truncatedTooltip(versionRef, `${instance.loader} ${instance.game_version}`)"
				class="m-0 w-full truncate text-sm font-medium capitalize leading-5 text-secondary"
			>
				{{ instance.loader }} {{ instance.game_version }}
			</p>
		</div>
		<div
			v-if="selected"
			class="pointer-events-none absolute inset-0 z-[3] rounded-xl ring-2 ring-inset ring-brand"
		/>
		<slot name="overlay" :compact="compactMode" />
	</div>
</template>
