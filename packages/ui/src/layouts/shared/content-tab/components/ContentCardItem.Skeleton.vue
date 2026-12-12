<script setup lang="ts">
import Skeleton from '#ui/components/base/Skeleton.vue'

withDefaults(
	defineProps<{
		showCheckbox?: boolean
		showEnabledFor?: boolean
		/** Varies the title width so a column of rows does not look stamped. */
		index?: number
	}>(),
	{ showCheckbox: true, showEnabledFor: false, index: 0 },
)

const titleWidths = ['w-40', 'w-56', 'w-32', 'w-48']
</script>

<template>
	<div
		role="presentation"
		aria-hidden="true"
		class="flex h-[74px] items-center justify-between gap-4 px-3"
	>
		<div class="flex min-w-0 flex-1 items-center gap-4">
			<Skeleton v-if="showCheckbox" class="size-5 shrink-0 !rounded-md" />
			<div class="flex min-w-0 items-center gap-3">
				<Skeleton class="size-12 shrink-0 !rounded-2xl" />
				<div class="flex min-w-0 flex-col gap-1.5">
					<Skeleton class="h-5" :class="titleWidths[index % titleWidths.length]" />
					<Skeleton class="h-4 w-28" />
				</div>
			</div>
		</div>
		<Skeleton v-if="showEnabledFor" class="hidden h-8 w-28 shrink-0 @lg:block" />
		<Skeleton class="hidden h-5 w-24 shrink-0 @md:block" />
		<div class="flex shrink-0 items-center gap-2">
			<Skeleton shape="pill" class="h-6 w-11" />
			<Skeleton class="size-8" />
		</div>
	</div>
</template>
