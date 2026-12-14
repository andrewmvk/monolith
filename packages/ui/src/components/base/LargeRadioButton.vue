<template>
	<button
		role="radio"
		:aria-checked="selected"
		:aria-disabled="disabled"
		class="px-4 py-3 text-left border-0 font-medium flex gap-2 transition-all cursor-pointer rounded-xl outline-none focus-visible:ring-2 focus-visible:ring-brand-shadow"
		:class="
			(selected ? 'bg-brand-soft text-brand-soft-ink' : 'bg-surface-3 text-primary') +
			(disabled ? ' opacity-50' : ' active:scale-[0.98] hover:brightness-[--hover-brightness]')
		"
		:disabled="disabled"
		@click="emit('select')"
	>
		<RadioButtonCheckedIcon
			v-if="selected"
			class="text-brand-strong h-5 w-5 shrink-0"
			aria-hidden="true"
		/>
		<RadioButtonIcon v-else class="h-5 w-5 shrink-0" aria-hidden="true" />
		<slot />
	</button>
</template>
<script setup lang="ts" generic="T">
import { RadioButtonCheckedIcon, RadioButtonIcon } from '@modrinth/assets'

const emit = defineEmits<{
	(e: 'select'): void
}>()

withDefaults(
	defineProps<{
		selected: boolean
		disabled?: boolean
	}>(),
	{
		disabled: false,
	},
)
</script>
