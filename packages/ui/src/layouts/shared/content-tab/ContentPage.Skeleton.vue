<script setup lang="ts">
import Skeleton from '#ui/components/base/Skeleton.vue'

import ContentCardTableSkeleton from './components/ContentCardTable.Skeleton.vue'

withDefaults(
	defineProps<{
		rows?: number
		/** Whether the page has a card for the linked modpack above the table. */
		managedContent?: boolean
		bottomPadding?: boolean
	}>(),
	{ rows: 8, managedContent: false, bottomPadding: true },
)
</script>

<template>
	<div
		role="presentation"
		aria-hidden="true"
		class="flex flex-col gap-4"
		:class="{ 'pb-6': bottomPadding }"
	>
		<Skeleton v-if="managedContent" class="h-[88px] w-full !rounded-2xl" />
		<div class="flex flex-col gap-2">
			<div class="flex flex-wrap items-center gap-2">
				<Skeleton class="h-10 min-w-0 flex-1" />
				<div class="flex gap-2">
					<Skeleton class="h-10 w-36" />
					<Skeleton class="h-10 w-32" />
				</div>
			</div>
			<div class="flex items-center gap-2">
				<Skeleton shape="pill" class="h-8 w-20" />
				<Skeleton shape="pill" class="h-8 w-24" />
				<Skeleton shape="pill" class="h-8 w-16" />
			</div>
		</div>
		<ContentCardTableSkeleton :rows="rows" />
	</div>
</template>
