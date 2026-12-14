<template>
	<div class="flex items-center gap-2">
		<FilterIcon class="size-5 shrink-0 text-secondary" />
		<div class="filter-pills__chips flex flex-wrap items-center gap-1.5">
			<button
				type="button"
				:class="pillClass(modelValue.length === 0)"
				:aria-pressed="modelValue.length === 0"
				@click="modelValue = []"
			>
				<slot name="all"> All </slot>
			</button>
			<button
				v-for="option in options"
				:key="option.id"
				type="button"
				:class="pillClass(modelValue.includes(option.id))"
				:aria-pressed="modelValue.includes(option.id)"
				@click="toggle(option.id)"
			>
				{{ option.label }}
			</button>
		</div>
	</div>
</template>

<script setup lang="ts">
import { FilterIcon } from '@modrinth/assets'

export interface FilterPillOption {
	id: string
	label: string
}

const modelValue = defineModel<string[]>({ required: true })

defineProps<{
	options: FilterPillOption[]
}>()

function pillClass(active: boolean) {
	return [
		'h-8 cursor-pointer rounded-lg border-0 px-3 text-sm font-medium leading-5 transition-[background-color,color,transform] duration-100 active:scale-[0.97] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-shadow',
		active ? 'bg-brand-soft text-brand-soft-ink' : 'bg-surface-3 text-primary hover:bg-surface-4',
	]
}

function toggle(id: string) {
	if (modelValue.value.includes(id)) {
		modelValue.value = modelValue.value.filter((f) => f !== id)
	} else {
		modelValue.value = [...modelValue.value, id]
	}
}
</script>
