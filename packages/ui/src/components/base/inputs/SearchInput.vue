<template>
	<Input
		ref="inputRef"
		v-model="model"
		:icon="SearchIcon"
		type="search"
		:size="size"
		:clearable="clearable"
		autocomplete="off"
		:spellcheck="false"
		input-class="[&::-webkit-search-cancel-button]:hidden [&::-webkit-search-decoration]:hidden"
	/>
</template>

<script setup lang="ts">
import { SearchIcon } from '@modrinth/assets'
import { ref } from 'vue'

import Input from './Input.vue'

/**
 * The one search field. Same height, radius and padding as the matching
 * ButtonFrame size: `standard` is h-9 (md buttons), `small` is h-8 (sm buttons).
 * Other props and attributes (placeholder, disabled, wrapper-class, class, id...)
 * pass through to `Input`.
 */
const model = defineModel<string | number | undefined>()

withDefaults(
	defineProps<{
		size?: 'small' | 'standard'
		clearable?: boolean
	}>(),
	{
		size: 'standard',
		clearable: true,
	},
)

const inputRef = ref<InstanceType<typeof Input>>()

defineExpose({
	focus: () => inputRef.value?.focus(),
	select: () => inputRef.value?.select(),
	setSelectionRange: (start: number, end: number) => inputRef.value?.setSelectionRange(start, end),
})
</script>
