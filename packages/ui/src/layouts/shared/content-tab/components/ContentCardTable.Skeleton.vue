<script setup lang="ts">
import Skeleton from '#ui/components/base/Skeleton.vue'

import ContentCardItemSkeleton from './ContentCardItem.Skeleton.vue'

withDefaults(
	defineProps<{
		rows?: number
		showCheckbox?: boolean
		showEnabledFor?: boolean
		flat?: boolean
	}>(),
	{ rows: 8, showCheckbox: true, showEnabledFor: false, flat: false },
)
</script>

<template>
	<div
		role="presentation"
		aria-hidden="true"
		class="@container relative overflow-clip border border-solid border-surface-4 shadow-sm"
		:class="flat ? 'border-x-0' : 'rounded-[20px]'"
	>
		<div
			class="flex h-12 items-center justify-between gap-4 bg-surface-3 px-3"
			:class="flat ? '' : 'rounded-t-[20px]'"
		>
			<div class="flex items-center gap-4">
				<Skeleton v-if="showCheckbox" class="size-5 shrink-0 !rounded-md" />
				<Skeleton class="h-4 w-16" />
			</div>
			<Skeleton class="h-4 w-14" />
		</div>
		<ContentCardItemSkeleton
			v-for="n in rows"
			:key="n"
			:index="n"
			:show-checkbox="showCheckbox"
			:show-enabled-for="showEnabledFor"
			class="border-0 border-t border-solid border-surface-4"
			:class="[
				n % 2 === 0 ? 'bg-surface-1.5' : 'bg-surface-2',
				n === rows && !flat ? 'rounded-b-[20px]' : '',
			]"
		/>
	</div>
</template>
