<script setup lang="ts">
defineProps<{
	title: string
	compact?: boolean
}>()
</script>

<template>
	<span
		class="project-card-title min-w-0 shrink truncate font-display text-base font-semibold leading-6 text-contrast m-0 smart-clickable:underline-on-hover"
	>
		{{ title }}
	</span>
</template>
