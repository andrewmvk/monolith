<template>
	<button
		v-if="!armed"
		type="button"
		:aria-label="label"
		aria-haspopup="dialog"
		aria-expanded="false"
		:class="TRIGGER_CLASS"
		@pointerenter="armed = true"
		@pointerdown="armed = true"
		@focus="armWithFocus"
	>
		<component :is="icon" class="size-3.5" aria-hidden="true" />
		<span aria-hidden="true">{{ entries.length }}</span>
	</button>
	<FloatingMenu
		v-else
		bare
		:arrow="false"
		:distance="6"
		placement="bottom-start"
		panel-class="rounded-xl border border-solid border-surface-4 bg-surface-3 text-primary shadow-[var(--shadow-floating)]"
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
			class="inline-flex shrink-0 cursor-pointer items-center gap-0.5 rounded-md border-0 bg-surface-control h-6 px-2 text-xs font-semibold text-secondary transition-colors hover:bg-surface-control-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-shadow"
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
					<p class="m-0 font-display text-base font-semibold leading-6 text-contrast">
						{{ label }}
					</p>
					<p class="m-0 text-sm text-secondary">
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

import ContentRelationsList from './content-relations-list.vue'
import type { RelationEntry } from './types'
import { type RelationDirection, relationMessages, useRelationText } from './use-relation-text'

const FOCUSABLE = 'button:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])'
const TRIGGER_CLASS =
	'inline-flex shrink-0 cursor-pointer items-center gap-0.5 rounded-md border-0 bg-surface-control h-6 px-2 text-xs font-semibold text-secondary transition-colors hover:bg-surface-control-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-shadow'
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

const armed = ref(false)
const trigger = ref<HTMLButtonElement>()
const panel = ref<HTMLElement>()
function armWithFocus() {
	armed.value = true
	nextTick(() => trigger.value?.focus())
}

const isOpen = ref(false)
const panelId = `content-relations-${useId()}`

const label = computed(() => relationLabel(props.direction, props.entries.length))
const summary = computed(() => relationSummary(props.direction, props.entries))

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
