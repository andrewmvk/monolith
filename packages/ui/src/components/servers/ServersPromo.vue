<script setup lang="ts">
import { RightArrowIcon, XIcon } from '@modrinth/assets'

import { ButtonLink, IconButton } from '#ui/components/base/buttons'

const emit = defineEmits<{
	(e: 'close'): void
}>()

withDefaults(
	defineProps<{
		link: string
		closable?: boolean
	}>(),
	{
		closable: true,
	},
)
</script>
<template>
	<div class="relative grid grid-cols-[1fr_auto] overflow-hidden rounded-xl bg-surface-2 p-4">
		<div class="flex flex-col gap-2">
			<span class="font-display text-lg leading-tight font-semibold text-contrast"
				>Want to play with <br />
				<span class="text-brand-strong">your friends?</span></span
			>
			<span class="text-sm font-medium">Create a server with Modrinth in just a few clicks.</span>
		</div>
		<div class="flex flex-col items-end justify-end z-10">
			<ButtonLink type="colored" color="brand" :to="link">
				View plans <RightArrowIcon />
			</ButtonLink>
		</div>
		<div class="absolute top-2 right-2 z-10">
			<IconButton
				v-if="closable"
				v-tooltip="`Don't show again`"
				class="!size-6 !rounded"
				size="xs"
				:label="`Don't show again`"
				@click="emit('close')"
			>
				<XIcon aria-hidden="true" />
			</IconButton>
		</div>
	</div>
</template>
