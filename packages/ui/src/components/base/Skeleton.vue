<script setup lang="ts">
withDefaults(
	defineProps<{
		/** `rounded` matches inputs and buttons, `pill` matches tags and chips, `circle` matches icons. */
		shape?: 'rounded' | 'pill' | 'circle' | 'square'
	}>(),
	{ shape: 'rounded' },
)
</script>

<template>
	<div
		aria-hidden="true"
		class="skeleton animate-pulse bg-surface-4"
		:class="{
			'rounded-lg': shape === 'rounded',
			'rounded-full': shape === 'pill' || shape === 'circle',
			'aspect-square': shape === 'circle',
		}"
	/>
</template>
