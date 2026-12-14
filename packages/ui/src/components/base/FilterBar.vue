<template>
	<div
		v-if="(showAllOptions && options.length > 0) || options.length > 1"
		class="flex flex-wrap gap-1 items-center"
	>
		<FilterIcon class="text-secondary h-5 w-5 mr-1" />
		<button
			v-for="filter in options"
			:key="`filter-${filter.id}`"
			:class="`h-8 px-3 rounded-lg text-sm font-medium leading-none border-none cursor-pointer active:scale-[0.97] duration-100 transition-[background-color,color,transform] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-shadow ${selectedFilters.includes(filter.id) ? 'bg-brand-soft text-brand-soft-ink' : 'bg-surface-3 text-primary hover:bg-surface-4'}`"
			@click="toggleFilter(filter.id)"
		>
			{{ formatMessage(filter.message) }}
		</button>
	</div>
</template>

<script setup lang="ts">
import { FilterIcon } from '@modrinth/assets'
import { watch } from 'vue'

import { type MessageDescriptor, useVIntl } from '../../composables/i18n'

const { formatMessage } = useVIntl()

export type FilterBarOption = {
	id: string
	message: MessageDescriptor
}

const selectedFilters = defineModel<string[]>({ required: true })

const props = defineProps<{
	options: FilterBarOption[]
	showAllOptions?: boolean
}>()

watch(
	() => props.options,
	() => {
		for (let i = 0; i < selectedFilters.value.length; i++) {
			const option = selectedFilters.value[i]
			if (!props.options.some((x) => x.id === option)) {
				selectedFilters.value.splice(i, 1)
			}
		}
	},
)

function toggleFilter(option: string) {
	if (selectedFilters.value.includes(option)) {
		selectedFilters.value.splice(selectedFilters.value.indexOf(option), 1)
	} else {
		selectedFilters.value.push(option)
	}
}
</script>
