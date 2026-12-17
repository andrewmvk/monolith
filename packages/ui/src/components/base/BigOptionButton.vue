<template>
	<button
		class="group flex w-full enabled:hover:cursor-pointer items-center gap-3 rounded-xl p-3 text-left transition-[background-color,box-shadow,filter,opacity,transform] duration-150 ease-out enabled:hover:brightness-[--hover-brightness] enabled:active:scale-[0.98] focus-visible:outline-none enabled:focus-visible:brightness-[--hover-brightness] enabled:focus-visible:ring-2 enabled:focus-visible:ring-brand-shadow disabled:cursor-not-allowed disabled:opacity-50 border-none"
		:class="selected ? 'bg-brand-soft' : 'bg-surface-3'"
		:disabled="disabled"
		@click="$emit('click')"
	>
		<div
			class="flex h-14 w-14 shrink-0 items-center justify-center rounded-lg"
			:class="selected ? 'bg-brand-highlight' : 'bg-surface-4'"
		>
			<component
				:is="icon"
				class="size-8 text-secondary"
				:class="selected ? '!stroke-brand' : ''"
				stroke-width="1.5"
			/>
		</div>
		<div class="flex flex-1 flex-col gap-1">
			<span class="text-base font-semibold text-contrast">{{ title }}</span>
			<span class="text-sm font-medium text-primary">{{ description }}</span>
		</div>
		<ChevronRightIcon
			class="size-5 shrink-0 text-secondary opacity-0 transition-opacity duration-100"
			:class="{ 'group-hover:opacity-100': !disabled }"
		/>
	</button>
</template>

<script setup lang="ts">
import { ChevronRightIcon } from '@modrinth/assets'
import type { Component } from 'vue'

defineProps<{
	icon: Component
	title: string
	description: string
	selected?: boolean
	disabled?: boolean
}>()

defineEmits<{
	(e: 'click'): void
}>()
</script>
