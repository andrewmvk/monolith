<script setup lang="ts">
import Skeleton from '#ui/components/base/Skeleton.vue'
import TableSkeleton from '#ui/components/base/Table.Skeleton.vue'

import { useBackupHistoryColumns } from './history-columns'

withDefaults(defineProps<{ rows?: number }>(), { rows: 4 })

const columns = useBackupHistoryColumns(false)
</script>

<template>
	<div role="presentation" aria-hidden="true" class="@container">
		<TableSkeleton
			:columns="columns"
			:rows="rows"
			show-selection
			table-min-width="40rem"
			class="hidden @[44rem]:block"
		/>
		<div class="flex flex-col gap-2 @[44rem]:hidden">
			<Skeleton v-for="n in rows" :key="n" class="h-20 w-full !rounded-2xl" />
		</div>
	</div>
</template>
