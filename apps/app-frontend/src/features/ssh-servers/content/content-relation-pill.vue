<template>
	<FloatingMenu
		bare
		:arrow="false"
		:distance="6"
		placement="bottom-start"
		panel-class="rounded-[14px] bg-surface-3 text-primary shadow-lg ring-1 ring-surface-5"
		@open="onOpen"
		@close="isOpen = false"
	>
		<button
			ref="trigger"
			v-tooltip="{ text: summary, class: TOOLTIP_CLASS }"
			type="button"
			:aria-label="label"
			aria-haspopup="dialog"
			:aria-expanded="isOpen"
			:aria-controls="panelId"
			class="inline-flex h-5 shrink-0 cursor-pointer items-center gap-0.5 rounded-full border border-solid border-surface-5 bg-surface-4 px-1.5 text-xs font-semibold leading-none text-secondary transition-colors hover:bg-surface-5 focus-visible:outline-none focus-visible:ring-4 focus-visible:ring-brand-shadow"
		>
			<component :is="icon" class="size-3.5" aria-hidden="true" />
			<span aria-hidden="true">{{ entries.length }}</span>
		</button>
		<template #popper="{ hide }">
			<div
				:id="panelId"
				ref="panel"
				role="dialog"
				:aria-label="label"
				tabindex="-1"
				class="flex w-[min(22rem,calc(100vw-1rem))] flex-col gap-2 p-3 outline-none"
				@keydown.esc.stop.prevent="closeAndRestoreFocus(hide)"
				@keydown.tab="onTab($event, hide)"
			>
				<div class="flex flex-col gap-0.5 px-1">
					<p class="m-0 text-base font-semibold leading-6 text-contrast">{{ label }}</p>
					<p v-if="hasListedEntry" class="m-0 text-sm text-secondary">
						{{ formatMessage(relationMessages.revealHint) }}
					</p>
				</div>
				<ContentRelationsList
					:entries="entries"
					interactive
					@select="
						(path) => {
							hide()
							emit('reveal', path)
						}
					"
				/>
			</div>
		</template>
	</FloatingMenu>
</template>

<script setup lang="ts">
import { FloatingMenu, useVIntl } from '@modrinth/ui'
import { type Component, computed, nextTick, ref, useId } from 'vue'

import type { RelationEntry } from './content-relations'
import ContentRelationsList from './content-relations-list.vue'
import { type RelationDirection, relationMessages, useRelationText } from './use-relation-text'

const FOCUSABLE = 'button:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])'
const TOOLTIP_CLASS = 'max-w-[20rem] whitespace-normal break-words !leading-5'

const props = defineProps<{
	direction: RelationDirection
	icon: Component
	entries: RelationEntry[]
}>()

const emit = defineEmits<{
	reveal: [path: string]
}>()

const { formatMessage } = useVIntl()
const { relationLabel, relationSummary } = useRelationText()

const trigger = ref<HTMLButtonElement>()
const panel = ref<HTMLElement>()
const isOpen = ref(false)
const panelId = `content-relations-${useId()}`

const label = computed(() => relationLabel(props.direction, props.entries.length))
const summary = computed(() => relationSummary(props.direction, props.entries))
const hasListedEntry = computed(() => props.entries.some((entry) => entry.listed))

function focusables() {
	return [...(panel.value?.querySelectorAll<HTMLElement>(FOCUSABLE) ?? [])]
}

function onOpen() {
	isOpen.value = true
	void nextTick(() => (focusables()[0] ?? panel.value)?.focus())
}

function closeAndRestoreFocus(hide: () => void) {
	hide()
	void nextTick(() => trigger.value?.focus())
}

function onTab(event: KeyboardEvent, hide: () => void) {
	const items = focusables()
	const active = event.target
	const leaving = event.shiftKey
		? active === items[0] || active === panel.value
		: active === items[items.length - 1]
	if (items.length === 0 || leaving) {
		event.preventDefault()
		closeAndRestoreFocus(hide)
	}
}
</script>
