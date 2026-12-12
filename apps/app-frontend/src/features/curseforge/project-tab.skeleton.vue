<script setup lang="ts">
import { Skeleton } from '@modrinth/ui'

defineProps<{ kind: 'description' | 'versions' }>()

const lineWidths = ['w-full', 'w-11/12', 'w-full', 'w-3/4', 'w-full', 'w-5/6', 'w-2/3']
</script>

<template>
	<div
		v-if="kind === 'description'"
		role="presentation"
		aria-hidden="true"
		class="flex flex-col gap-3"
	>
		<Skeleton class="h-7 w-1/3" />
		<Skeleton v-for="(width, index) in lineWidths" :key="index" class="h-4" :class="width" />
		<Skeleton class="mt-2 h-48 w-full !rounded-2xl" />
		<Skeleton
			v-for="(width, index) in lineWidths.slice(0, 4)"
			:key="`b${index}`"
			class="h-4"
			:class="width"
		/>
	</div>
	<div v-else role="presentation" aria-hidden="true" class="flex flex-col gap-2">
		<div
			v-for="n in 6"
			:key="n"
			class="flex h-[72px] items-center gap-4 rounded-2xl border border-solid border-surface-4 bg-surface-3 px-4"
		>
			<Skeleton class="size-10 shrink-0" />
			<div class="flex flex-1 flex-col gap-1.5">
				<Skeleton class="h-5 w-48 max-w-full" />
				<Skeleton class="h-4 w-32" />
			</div>
			<Skeleton class="hidden h-5 w-20 sm:block" />
			<Skeleton class="size-9 shrink-0" />
		</div>
	</div>
</template>
