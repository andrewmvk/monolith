<script setup lang="ts">
import Skeleton from '../base/Skeleton.vue'
</script>

<template>
	<div
		role="presentation"
		aria-hidden="true"
		class="flex flex-row items-center overflow-x-hidden rounded-2xl border-[1px] border-solid border-surface-4 bg-bg-raised p-4"
	>
		<Skeleton class="size-16 shrink-0 !rounded-xl" />
		<div class="ml-4 flex flex-col gap-1.5">
			<div class="flex flex-row items-center gap-2.5">
				<Skeleton class="h-7 w-48" />
				<Skeleton shape="pill" class="h-7 w-24" />
			</div>
			<div class="flex flex-row items-center gap-2">
				<Skeleton class="h-5 w-20" />
				<Skeleton class="h-5 w-16" />
				<Skeleton class="h-5 w-28" />
			</div>
		</div>
	</div>
</template>
