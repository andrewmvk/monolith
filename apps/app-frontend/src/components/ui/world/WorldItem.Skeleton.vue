<script setup lang="ts">
import { Avatar, Skeleton } from '@modrinth/ui'

withDefaults(defineProps<{ cardBackground?: 'raised' | 'surface-2' }>(), {
	cardBackground: 'raised',
})
</script>

<template>
	<div
		role="presentation"
		aria-hidden="true"
		class="grid min-h-20 grid-cols-[auto_minmax(0,3fr)_minmax(0,4fr)_auto] items-center gap-2 rounded-[20px] border border-solid border-surface-4 p-3"
		:class="cardBackground === 'raised' ? 'bg-bg-raised' : 'bg-surface-2'"
	>
		<Avatar skeleton size="48px" no-shadow class="!rounded-[14px]" />
		<div class="flex h-full flex-col justify-center gap-1.5">
			<Skeleton class="h-5 w-40 max-w-full" />
			<Skeleton class="h-4 w-24" />
		</div>
		<div class="flex flex-col justify-center gap-1.5">
			<Skeleton class="h-4 w-3/4" />
			<Skeleton class="h-4 w-1/2" />
		</div>
		<div class="flex items-center gap-2">
			<Skeleton class="h-10 w-20" />
			<Skeleton class="size-10" />
		</div>
	</div>
</template>
