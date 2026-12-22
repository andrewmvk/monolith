<script setup lang="ts">
import { Skeleton } from '@modrinth/ui'

withDefaults(
	defineProps<{
		/** The line above the list with the refresh button. */
		header?: boolean
		/** The row with the automatic updates switch, shown for instances. */
		automatic?: boolean
	}>(),
	{ header: true, automatic: false },
)

const groups = [
	{ title: 'w-28', rows: [56, 44, 64, 40, 52] },
	{ title: 'w-36', rows: [48, 60, 42, 54] },
	{ title: 'w-24', rows: [58, 46, 50] },
]
</script>

<template>
	<div class="flex flex-col gap-6" role="presentation" aria-hidden="true">
		<div v-if="header" class="flex items-start justify-between gap-4">
			<div class="flex min-w-0 flex-1 flex-col gap-2 py-0.5">
				<Skeleton class="h-4 w-full max-w-[34rem]" />
				<Skeleton class="h-4 w-2/3 max-w-[22rem]" />
			</div>
			<Skeleton class="size-9 shrink-0" />
		</div>
		<div v-if="automatic" class="flex items-center justify-between gap-6">
			<div class="flex flex-col gap-1">
				<Skeleton class="h-6 w-56" />
				<Skeleton class="h-5 w-80 max-w-full" />
			</div>
			<Skeleton class="h-6 w-12 shrink-0 !rounded-full" />
		</div>
		<div class="flex flex-col gap-4">
			<section v-for="(group, index) in groups" :key="index" class="overflow-hidden rounded-xl">
				<header class="flex min-h-11 items-center gap-3 bg-surface-3 px-4 py-2">
					<Skeleton class="size-4 shrink-0 !bg-surface-4" />
					<Skeleton class="h-4 !bg-surface-4" :class="group.title" />
					<Skeleton class="h-4 w-6 !bg-surface-4" />
				</header>
				<ul class="m-0 flex list-none flex-col divide-y divide-surface-3 bg-surface-1 p-0">
					<li
						v-for="(name, row) in group.rows"
						:key="row"
						class="flex min-h-12 items-center gap-3 px-4 py-2"
					>
						<Skeleton class="size-5 shrink-0" />
						<div class="flex min-w-0 flex-1 flex-col gap-1">
							<Skeleton class="h-4 max-w-full" :style="{ width: `${name * 4}px` }" />
							<Skeleton class="h-3 w-40 max-w-full" />
						</div>
						<Skeleton class="h-4 w-16 shrink-0" />
						<Skeleton class="size-8 shrink-0" />
					</li>
				</ul>
			</section>
		</div>
	</div>
</template>
