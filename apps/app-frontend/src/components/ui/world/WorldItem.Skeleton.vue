<script setup lang="ts">
import '@/components/ui/instance-card.css'

import { Avatar, Skeleton } from '@modrinth/ui'

withDefaults(defineProps<{ cardBackground?: 'raised' | 'surface-2' }>(), {
	cardBackground: 'surface-2',
})
</script>

<template>
	<div
		role="presentation"
		aria-hidden="true"
		class="instance-card instance-row-card"
		:class="{ '!bg-surface-3': cardBackground === 'raised' }"
	>
		<Avatar skeleton size="5rem" no-shadow class="instance-card-icon" />
		<div class="flex min-w-0 flex-col justify-center gap-1.5">
			<Skeleton class="h-5 w-40 max-w-full" />
			<Skeleton class="h-4 w-24 max-w-full" />
		</div>
		<div class="flex min-w-0 flex-col justify-center gap-1.5">
			<Skeleton class="h-4 w-3/4" />
			<Skeleton class="h-4 w-1/2" />
		</div>
		<div class="flex items-center gap-1">
			<Skeleton class="h-9 w-20" />
			<Skeleton class="size-9" />
		</div>
	</div>
</template>
