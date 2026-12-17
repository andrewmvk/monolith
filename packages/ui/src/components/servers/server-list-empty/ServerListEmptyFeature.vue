<template>
	<div class="flex items-start gap-4">
		<div
			class="flex size-10 shrink-0 items-center justify-center rounded-lg bg-brand-soft text-brand-soft-ink"
		>
			<component :is="icon" class="size-5" aria-hidden="true" />
		</div>
		<div class="flex min-w-0 flex-col gap-0.5">
			<p class="m-0 font-display text-lg font-semibold leading-6 text-contrast">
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

defineProps<{
	icon: Component
	title: string
	description: string
}>()
</script>
