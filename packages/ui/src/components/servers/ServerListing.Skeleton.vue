<script setup lang="ts">
import Skeleton from '../base/Skeleton.vue'
</script>

<template>
	<div
		role="presentation"
		aria-hidden="true"
		class="flex flex-row items-center overflow-x-hidden rounded-xl bg-surface-2 p-4"
	>
		<Skeleton class="size-16 shrink-0 !rounded-lg" />
		<div class="ml-4 flex flex-col gap-1.5">
			<div class="flex flex-row items-center gap-3">
				<Skeleton class="h-7 w-48" />
				<Skeleton class="h-7 w-24" />
			</div>
			<div class="flex flex-row items-center gap-2">
				<Skeleton class="h-5 w-20" />
				<Skeleton class="h-5 w-16" />
				<Skeleton class="h-5 w-28" />
			</div>
		</div>
	</div>
</template>
