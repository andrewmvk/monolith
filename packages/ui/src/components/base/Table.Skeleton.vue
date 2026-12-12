<script setup lang="ts">
import Skeleton from './Skeleton.vue'
import type { TableColumn } from './Table.vue'

withDefaults(
	defineProps<{
		/** The columns of the table this stands in for, so the widths and the headers match. */
		columns: TableColumn[]
		rows?: number
		showSelection?: boolean
		tableMinWidth?: string
	}>(),
	{ rows: 5, showSelection: false },
)

const widths = ['w-3/4', 'w-1/2', 'w-2/3', 'w-5/6']
</script>

<template>
	<div
		role="presentation"
		aria-hidden="true"
		class="overflow-hidden rounded-2xl border border-solid border-surface-4"
	>
		<div class="overflow-x-auto overflow-y-hidden">
			<table
				class="w-full table-fixed border-separate border-spacing-0 border-surface-4"
				:style="tableMinWidth ? { minWidth: tableMinWidth } : undefined"
			>
				<colgroup>
					<col v-if="showSelection" class="w-12" />
					<col
						v-for="column in columns"
						:key="column.key"
						:style="column.width ? { width: column.width } : undefined"
					/>
				</colgroup>
				<thead>
					<tr class="bg-surface-3">
						<th v-if="showSelection" class="w-12" />
						<th
							v-for="column in columns"
							:key="column.key"
							class="h-12 pr-2 first:pl-4 last:pr-4"
							:class="`text-${column.align ?? 'left'}`"
						>
							<span v-if="column.label" class="font-semibold">{{ column.label }}</span>
						</th>
					</tr>
				</thead>
				<tbody>
					<tr v-for="n in rows" :key="n" :class="n % 2 === 1 ? 'bg-surface-2' : 'bg-surface-1.5'">
						<td
							v-if="showSelection"
							class="w-12 border-0 border-t border-solid border-surface-4 text-center"
						>
							<Skeleton class="mx-auto size-5 !rounded-md" />
						</td>
						<td
							v-for="(column, index) in columns"
							:key="column.key"
							class="h-14 overflow-hidden border-0 border-t border-solid border-surface-4 first:pl-4 last:pr-4"
							:class="`text-${column.align ?? 'left'}`"
						>
							<Skeleton
								class="h-4 max-w-full"
								:class="[
									widths[(n + index) % widths.length],
									column.align === 'right' ? 'ml-auto' : '',
								]"
							/>
						</td>
					</tr>
				</tbody>
			</table>
		</div>
	</div>
</template>
