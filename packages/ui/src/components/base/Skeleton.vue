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
		class="skeleton bg-surface-3"
		:class="{
			'rounded-lg': shape === 'rounded' || shape === 'pill',
			'rounded-full': shape === 'circle',
			'aspect-square': shape === 'circle',
		}"
	/>
</template>

<style scoped>
.skeleton {
	animation: skeleton-shimmer 1.6s ease-in-out infinite;
}

@keyframes skeleton-shimmer {
	0%,
	100% {
		background-color: var(--surface-3);
	}

	50% {
		background-color: var(--surface-4);
	}
}

@media (prefers-reduced-motion: reduce) {
	.skeleton {
		animation: none;
	}
}
</style>
