<script setup lang="ts">
import { onMounted, onScopeDispose, ref } from 'vue'

import { init_ads_window } from '@/helpers/ads.js'

const adsWrapper = ref<HTMLElement | null>(null)

let devicePixelRatioWatcher: MediaQueryList | null = null

function initDevicePixelRatioWatcher() {
	if (devicePixelRatioWatcher) {
		devicePixelRatioWatcher.removeEventListener('change', updateAdPosition)
	}

	devicePixelRatioWatcher = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`)
	devicePixelRatioWatcher.addEventListener('change', updateAdPosition)
}

onMounted(() => {
	updateAdPosition()

	window.addEventListener('resize', updateAdPosition)
	initDevicePixelRatioWatcher()
})

onScopeDispose(() => {
	window.removeEventListener('resize', updateAdPosition)
	devicePixelRatioWatcher?.removeEventListener('change', updateAdPosition)
})

function updateAdPosition() {
	if (adsWrapper.value) {
		init_ads_window()
		initDevicePixelRatioWatcher()
	}
}
</script>

<template>
	<div
		ref="adsWrapper"
		class="ad-parent relative flex w-full justify-center cursor-pointer bg-surface-1"
	>
		<a
			href="https://modrinth.com/hosting?from=app-placeholder"
			target="_blank"
			class="flex max-h-[250px] min-h-[250px] min-w-[300px] max-w-[300px] flex-col gap-4 rounded-[inherit]"
		>
			<img
				src="https://cdn.modrinth.com/hosting-oct-26-light.webp"
				alt="Get your next server on Modrinth."
				class="hidden rounded-[inherit] [.light_&]:block [.light-mode_&]:block"
			/>
			<img
				src="https://cdn.modrinth.com/hosting-oct-26-dark.webp"
				alt="Get your next server on Modrinth."
				class="rounded-[inherit] [.light_&]:hidden [.light-mode_&]:hidden"
			/>
		</a>
	</div>
</template>
