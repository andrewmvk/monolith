<template>
	<div
		v-if="tabs.length > 0"
		class="inline-flex w-fit items-center gap-1 rounded-xl bg-surface-1 p-1"
		:class="[
			wrap ? 'h-auto max-w-full flex-wrap' : 'overflow-x-auto',
			!wrap && (size === 'large' ? 'h-11' : 'h-9'),
		]"
		role="tablist"
	>
		<button
			v-for="(tab, index) in tabs"
			:key="tab.value"
			ref="tabButtons"
			type="button"
			class="flex min-h-6 shrink-0 cursor-pointer items-center justify-center gap-2 rounded-lg border-0 outline-none transition-[background-color,color,transform] active:scale-[0.97] focus-visible:ring-2 focus-visible:ring-brand-shadow disabled:cursor-not-allowed disabled:opacity-50"
			:class="[
				wrap ? 'h-8' : 'h-full',
				size === 'large' ? 'px-3 text-base font-medium' : 'px-2.5 text-sm font-medium',
				tab.value === value
					? color === 'gray'
						? 'bg-surface-3 text-contrast'
						: 'bg-brand-soft text-brand-soft-ink'
					: [
							'bg-transparent hover:bg-surface-2',
							size === 'large' ? 'text-contrast' : 'text-primary',
						],
			]"
			role="tab"
			:disabled="disabled"
			:aria-selected="tab.value === value"
			:tabindex="tab.value === value || (!hasSelectedTab && index === 0) ? 0 : -1"
			@click="selectTab(tab)"
			@keydown="onTabKeydown($event, index)"
		>
			<component
				:is="tab.icon"
				v-if="tab.icon"
				class="size-5 shrink-0"
				:class="
					tab.value === value
						? color === 'gray'
							? 'text-contrast'
							: 'text-brand-soft-ink'
						: 'text-secondary'
				"
			/>
			<span v-if="tab.label" class="text-nowrap">{{ tab.label }}</span>
			<slot name="after-label" :tab="tab" />
		</button>
	</div>
</template>

<script setup lang="ts">
import type { Component } from 'vue'
import { computed, ref } from 'vue'

export type TabsValue = string | number

export interface TabsTab {
	value: TabsValue
	label: string
	icon?: Component
}

const props = defineProps<{
	value: TabsValue
	tabs: TabsTab[]
	wrap?: boolean
	color?: 'green' | 'gray'
	size?: 'default' | 'large'
	disabled?: boolean
}>()

const emit = defineEmits<{
	'update:value': [value: TabsValue]
	change: [tab: TabsTab]
}>()

const tabButtons = ref<HTMLButtonElement[]>()

const hasSelectedTab = computed(() => props.tabs.some((tab) => tab.value === props.value))

function selectTab(tab: TabsTab) {
	if (props.disabled) return
	emit('update:value', tab.value)
	emit('change', tab)
}

function selectTabAtIndex(index: number) {
	const tab = props.tabs[index]
	if (!tab) return

	selectTab(tab)
	requestAnimationFrame(() => {
		tabButtons.value?.[index]?.focus()
	})
}

function onTabKeydown(event: KeyboardEvent, index: number) {
	if (props.disabled || props.tabs.length === 0) return

	const lastIndex = props.tabs.length - 1
	let nextIndex: number | undefined

	if (event.key === 'ArrowRight') {
		nextIndex = index === lastIndex ? 0 : index + 1
	} else if (event.key === 'ArrowLeft') {
		nextIndex = index === 0 ? lastIndex : index - 1
	} else if (event.key === 'Home') {
		nextIndex = 0
	} else if (event.key === 'End') {
		nextIndex = lastIndex
	}

	if (nextIndex === undefined) return

	event.preventDefault()
	selectTabAtIndex(nextIndex)
}
</script>
