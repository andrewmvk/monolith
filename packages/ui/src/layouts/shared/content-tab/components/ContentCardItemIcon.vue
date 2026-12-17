<script setup lang="ts">
import Avatar from '#ui/components/base/Avatar.vue'

import type { ContentCardEmbeddedIcon } from '../types'
import ContentCardItemEmbeddedIcon from './ContentCardItemEmbeddedIcon.vue'

defineProps<{
	src?: string | null
	fallbackUrl?: string | null
	embeddedIcon?: ContentCardEmbeddedIcon
	alt: string
	tintBy?: string
}>()
</script>

<template>
	<ContentCardItemEmbeddedIcon
		v-if="embeddedIcon && !src"
		:src="src"
		:fallback-url="fallbackUrl"
		:embedded-icon="embeddedIcon"
		:alt="alt"
		:tint-by="tintBy"
	/>
	<Avatar
		v-else
		:src="src ?? embeddedIcon?.fallbackUrl ?? fallbackUrl ?? undefined"
		:alt="alt"
		:tint-by="tintBy"
		size="3rem"
		no-shadow
		class="!rounded-lg border border-surface-5"
	/>
</template>
