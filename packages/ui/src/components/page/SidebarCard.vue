<script setup lang="ts">
import { injectPageContext } from '../../providers'

const { hierarchicalSidebarAvailable } = injectPageContext()

defineProps<{
	title: string
}>()
</script>
<template>
	<div
		class="flex flex-col gap-3 p-4 pt-3"
		:class="{ 'mb-4 last:mb-0 rounded-xl bg-surface-2': !hierarchicalSidebarAvailable }"
	>
		<h2 class="m-0 font-display text-base font-semibold">{{ title }}</h2>
		<slot />
	</div>
</template>
