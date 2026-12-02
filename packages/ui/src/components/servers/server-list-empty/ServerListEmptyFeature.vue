<template>
	<div class="flex items-start gap-4">
		<div
			class="feature-icon relative flex size-10 shrink-0 items-center justify-center overflow-hidden rounded-[0.875rem] border border-solid bg-surface-1 text-brand"
		>
			<div class="feature-icon-gradient absolute left-[-1px] top-[-1px] size-[6.25rem]" />
			<div class="feature-icon-shade absolute left-[-1px] top-[-1px] size-[6.25rem]" />
			<img
				:src="iconTexture"
				alt=""
				class="absolute left-1/2 top-1/2 h-[6.25rem] w-[9.8125rem] max-w-none -translate-x-1/2 -translate-y-1/2 object-cover opacity-40 mix-blend-luminosity"
			/>
			<component :is="icon" class="feature-icon-glyph relative size-5" aria-hidden="true" />
		</div>
		<div class="flex min-w-0 flex-col gap-0.5">
			<p class="m-0 text-lg font-semibold leading-6 text-contrast">
				{{ title }}
			</p>
			<p class="m-0 text-sm leading-5 text-primary">
				{{ description }}
			</p>
		</div>
	</div>
</template>

<script setup lang="ts">
import type { Component } from 'vue'

import iconTexture from '#ui/assets/welcome/icon-texture.png'

defineProps<{
	icon: Component
	title: string
	description: string
}>()
</script>

<style scoped>
.feature-icon {
	border-color: color-mix(in srgb, var(--color-text-primary) 10%, transparent);
	box-shadow:
		0 0 0 1px color-mix(in srgb, var(--color-brand) 30%, var(--surface-1)),
		var(--shadow-card),
		0 0 3.75rem color-mix(in srgb, var(--color-brand) 10%, transparent);
}

.feature-icon-gradient {
	background: linear-gradient(180deg, var(--color-green-800) 0%, var(--color-green-950) 100%);
	opacity: 0.5;
}

.feature-icon-shade {
	background: linear-gradient(
		-14deg,
		color-mix(in srgb, var(--color-green-950) 37%, transparent) 8%,
		transparent 86%
	);
}

.feature-icon-glyph {
	filter: drop-shadow(0 1px 1px color-mix(in srgb, var(--color-green-950) 12%, transparent));
}
</style>
