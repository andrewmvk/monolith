<template>
	<AutoLink
		:to="to"
		class="flex mb-3 leading-none items-center gap-1 font-display text-primary text-lg font-semibold hover:underline group w-fit"
	>
		<slot />
		<ChevronRightIcon
			class="h-5 w-5 stroke-[3px] group-hover:translate-x-1 transition-transform group-hover:text-brand-strong"
		/>
	</AutoLink>
</template>

<script setup lang="ts">
import { ChevronRightIcon } from '@modrinth/assets'

import AutoLink from './AutoLink.vue'

defineProps<{
	to: unknown
}>()
</script>
