<script setup lang="ts">
import Skeleton from '#ui/components/base/Skeleton.vue'

import HistoryTableSkeleton from './history-table.skeleton.vue'
</script>

<template>
	<div role="presentation" aria-hidden="true" class="flex flex-col gap-6">
		<div class="grid gap-3 md:grid-cols-2">
			<Skeleton v-for="n in 2" :key="n" class="min-h-[145px] w-full !rounded-[20px]" />
		</div>
		<section class="flex flex-col gap-4">
			<Skeleton class="h-8 w-40" />
			<div class="flex flex-col gap-2 md:flex-row">
				<Skeleton class="h-10 min-w-0 md:flex-1" />
				<Skeleton class="h-12 w-40 shrink-0" />
			</div>
			<HistoryTableSkeleton />
		</section>
	</div>
</template>
