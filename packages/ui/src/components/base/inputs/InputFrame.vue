<template>
	<div
		v-bind="$attrs"
		class="group/input min-w-0 touch-manipulation border border-solid font-medium text-primary shadow-none transition-[background-color,border-color,box-shadow,color] focus-within:text-contrast focus-within:ring-2 focus-within:ring-brand-shadow"
		:class="[
			multiline ? 'flex w-full items-start gap-2 rounded-lg px-3 py-2' : sizeClass,
			appearanceClass,
			disabled ? 'cursor-not-allowed opacity-50' : '',
		]"
		:data-disabled="disabled || undefined"
		:data-invalid="invalid || undefined"
	>
		<slot name="leading" />
		<slot />
		<slot name="trailing" />
	</div>
</template>

<script setup lang="ts">
import { computed } from 'vue'

import type { InputAppearance, InputSize } from './types'

defineOptions({ inheritAttrs: false })

const props = withDefaults(
	defineProps<{
		appearance?: InputAppearance
		disabled?: boolean
		invalid?: boolean
		multiline?: boolean
		size?: InputSize
	}>(),
	{
		appearance: 'surface',
		disabled: false,
		invalid: false,
		multiline: false,
		size: 'standard',
	},
)

const sizeClass = computed(
	() =>
		({
			small: 'inline-flex h-8 items-center gap-2 rounded-lg px-3',
			standard: 'inline-flex h-9 items-center gap-2 rounded-lg px-3',
			medium: 'inline-flex h-10 items-center gap-2 rounded-lg px-4',
			large: 'inline-flex h-12 items-center gap-2 rounded-lg px-4',
		})[props.size],
)

const appearanceClass = computed(() => {
	if (props.invalid) return 'border-transparent bg-bg-red ring-2 ring-red'
	if (props.appearance === 'transparent') return 'border-transparent bg-transparent'
	if (props.appearance === 'raised') return 'border-transparent bg-surface-4 hover:bg-surface-5'
	if (props.appearance === 'button')
		return 'border-transparent bg-surface-control hover:bg-surface-control-hover'
	return 'border-transparent bg-surface-control hover:bg-surface-control-hover'
})
</script>
<style scoped>
:deep(input) {
	border-radius: 0;
}
</style>
