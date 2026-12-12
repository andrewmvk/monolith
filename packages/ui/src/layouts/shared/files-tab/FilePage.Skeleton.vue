<script setup lang="ts">
import Skeleton from '#ui/components/base/Skeleton.vue'

withDefaults(defineProps<{ rows?: number }>(), { rows: 9 })

const nameWidths = ['w-40', 'w-24', 'w-56', 'w-32', 'w-48', 'w-36']
</script>

<template>
	<div role="presentation" aria-hidden="true" class="flex w-full flex-col gap-4">
		<div class="flex flex-wrap items-center justify-between gap-2">
			<Skeleton class="h-10 w-64 max-w-full" />
			<div class="flex gap-2">
				<Skeleton class="h-10 w-48" />
				<Skeleton class="h-10 w-28" />
			</div>
		</div>
		<div
			class="@container relative flex flex-col overflow-clip rounded-[20px] border border-solid border-surface-4 shadow-sm"
		>
			<div
				class="flex h-12 items-center justify-between gap-4 rounded-t-[20px] bg-surface-3 pl-3 pr-4"
			>
				<div class="flex flex-[2.5_1_0%] items-center gap-3">
					<Skeleton class="size-5 shrink-0 !rounded-md" />
					<Skeleton class="h-4 w-14" />
				</div>
				<Skeleton class="hidden h-4 min-w-[100px] flex-[0.5_1_0%] @[640px]:block" />
				<Skeleton class="hidden h-4 min-w-[160px] flex-[0.6_1_0%] @[900px]:ml-8 @[500px]:block" />
				<Skeleton class="h-4 w-[51px] shrink-0 @[900px]:ml-8" />
			</div>
			<div
				v-for="n in rows"
				:key="n"
				class="flex h-12 w-full items-center justify-between gap-4 border-0 border-t border-solid border-surface-4 pl-3 pr-4"
				:class="[
					n % 2 === 1 ? 'bg-surface-2' : 'bg-surface-1.5',
					n === rows ? 'rounded-b-[20px]' : '',
				]"
			>
				<div class="flex min-w-0 flex-[2.5_1_0%] items-center gap-3">
					<Skeleton class="size-5 shrink-0 !rounded-md" />
					<Skeleton class="size-5 shrink-0" />
					<Skeleton class="h-4" :class="nameWidths[n % nameWidths.length]" />
				</div>
				<Skeleton class="hidden h-4 min-w-[100px] max-w-16 flex-[0.5_1_0%] @[640px]:block" />
				<Skeleton
					class="hidden h-4 min-w-[160px] max-w-32 flex-[0.6_1_0%] @[900px]:ml-8 @[500px]:block"
				/>
				<div class="w-[51px] shrink-0 @[900px]:ml-8" />
			</div>
		</div>
	</div>
</template>
