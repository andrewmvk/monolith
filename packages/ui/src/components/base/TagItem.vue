<template>
	<button
		v-if="action"
		:class="[
			baseClass,
			'transition-[transform,filter] active:scale-[0.95] cursor-pointer hover:brightness-[var(--hover-brightness)]',
		]"
		@click="action"
	>
		<slot />
	</button>
	<div v-else :class="baseClass">
		<slot />
	</div>
</template>
<script setup lang="ts">
defineProps<{
	action?: (event: MouseEvent) => void
}>()

const baseClass =
	'tag-item text-nowrap h-6 px-2 rounded-md font-medium text-xs inline-flex items-center gap-1 [&>svg]:shrink-0 [&>svg]:h-4 [&>svg]:w-4'
</script>

<style scoped>
.tag-item {
	background-color: var(--_bg-color, var(--surface-control));
	background-image: linear-gradient(
		color-mix(in oklab, var(--_color) 14%, transparent),
		color-mix(in oklab, var(--_color) 14%, transparent)
	);
	color: var(--_color, var(--color-secondary));
}
</style>
