<script setup lang="ts">
import type { Component } from 'vue'
import { type RouteLocationRaw, RouterLink } from 'vue-router'

defineProps<{
	title: string
	icon: Component
	value?: string
	secondary?: string | null
	to?: RouteLocationRaw | null
}>()
</script>

<template>
	<component
		:is="to ? RouterLink : 'div'"
		:to="to ?? undefined"
		class="@container relative isolate min-h-[145px] w-full overflow-hidden rounded-xl bg-surface-2 p-4"
		:class="
			to
				? 'cursor-pointer transition-transform duration-100 hover:bg-surface-2.5 active:scale-[0.98]'
				: ''
		"
	>
		<div class="relative z-10 flex flex-col gap-2">
			<div class="flex items-center justify-between">
				<span class="flex items-center gap-2 font-display text-base font-semibold text-primary">
					{{ title }}
				</span>
				<component :is="icon" class="relative z-10 size-5 text-secondary" aria-hidden="true" />
			</div>
			<span
				class="font-display text-3xl font-semibold tabular-nums text-contrast @[13rem]:text-4xl"
			>
				<slot name="value">
					<span class="flex flex-wrap items-baseline gap-x-1">
						<span class="whitespace-nowrap">{{ value }}</span>
						<span
							v-if="secondary"
							class="whitespace-nowrap text-sm font-normal tabular-nums text-secondary"
						>
							{{ secondary }}
						</span>
					</span>
				</slot>
			</span>
			<slot />
		</div>
		<slot name="background" />
	</component>
</template>
