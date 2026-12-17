<script setup lang="ts">
import { ExternalIcon } from '@modrinth/assets'

import { AutoLink } from '../../base'

export type ProjectCardAuthorDetails = {
	name: string
	link?: string
}

defineProps<{
	author: ProjectCardAuthorDetails
}>()
</script>

<template>
	<span class="min-w-0 shrink-[4] truncate text-sm leading-6 font-normal text-secondary">
		by
		<AutoLink
			:to="author.link"
			:class="
				author.link
					? 'custom-focus-indicator text-inherit outline-none group focus-visible:text-[--color-focus-ring] smart-clickable:allow-pointer-events'
					: ''
			"
		>
			<span
				class="group-focus:underline group-focus:brightness-[--hover-brightness] group-hover:brightness-[--hover-brightness] group-hover:underline"
			>
				{{ author.name }}
			</span>
			<ExternalIcon v-if="author.link?.startsWith('http')" class="shrink-0 ml-1" />
		</AutoLink>
	</span>
</template>
