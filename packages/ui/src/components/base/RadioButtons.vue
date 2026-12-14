<template>
	<div class="flex flex-col gap-1">
		<button
			v-for="(item, index) in items"
			:key="`radio-button-${index}`"
			class="p-0 py-2 px-2 w-fit border-0 font-medium flex gap-2 transition-all items-center cursor-pointer active:scale-95 hover:bg-surface-3 rounded-lg"
			:class="{
				'bg-brand-soft text-brand-soft-ink hover:!bg-brand-soft': selected === item,
				'text-primary bg-transparent': selected !== item,
			}"
			@click="selected = item"
		>
			<RadioButtonCheckedIcon v-if="selected === item" class="text-brand-strong h-5 w-5" />
			<RadioButtonIcon v-else class="h-5 w-5" />
			<slot :item="item" />
		</button>
	</div>
</template>
<script setup lang="ts" generic="T">
import { RadioButtonCheckedIcon, RadioButtonIcon } from '@modrinth/assets'
import { computed } from 'vue'

const props = withDefaults(
	defineProps<{
		modelValue: T
		items: T[]
		forceSelection?: boolean
	}>(),
	{
		forceSelection: false,
	},
)

const emit = defineEmits(['update:modelValue'])

const selected = computed({
	get() {
		return props.modelValue
	},
	set(value) {
		emit('update:modelValue', value)
	},
})

if (props.items.length > 0 && props.forceSelection && !props.modelValue) {
	selected.value = props.items[0]
}
</script>
