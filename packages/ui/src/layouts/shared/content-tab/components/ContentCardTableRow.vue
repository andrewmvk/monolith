<script setup lang="ts">
import type { FunctionalComponent, VNode } from 'vue'
import { computed, inject } from 'vue'

import type { ContentCardTableItem, ContentSide } from '../types'
import { contentCardTableSlotsKey } from './content-card-table-slots'
import ContentCardItem from './ContentCardItem.vue'

interface Props {
	item: ContentCardTableItem
	index: number
	last: boolean
	selected: boolean
	highlighted: boolean
	layout: 'wide' | 'compact' | 'stacked' | 'narrow'
	showVersion: boolean
	enabledForColumn: boolean
	showSelection: boolean
	hideDelete: boolean
	hideActions: boolean
	flat: boolean
	hasDeleteListener: boolean
	hasUpdateListener: boolean
	hasSwitchVersionListener: boolean
}

const props = defineProps<Props>()

const emit = defineEmits<{
	select: [id: string, index: number, value: boolean, event?: MouseEvent]
	'update:enabled': [id: string, value: boolean]
	'update:enabled-for': [id: string, side: ContentSide, value: boolean]
	delete: [id: string, event: MouseEvent]
	update: [id: string]
	switchVersion: [id: string]
}>()

const slots = inject(contentCardTableSlotsKey, {})

const SlotRender: FunctionalComponent<{ render: () => VNode[] | undefined }> = (slotProps) =>
	slotProps.render()
SlotRender.props = ['render']

const itemListeners = computed(() => ({
	...(props.hasDeleteListener
		? { delete: (event: MouseEvent) => emit('delete', props.item.id, event) }
		: {}),
	...(props.hasUpdateListener ? { update: () => emit('update', props.item.id) } : {}),
	...(props.hasSwitchVersionListener
		? { switchVersion: () => emit('switchVersion', props.item.id) }
		: {}),
}))

const backgroundClass = computed(() => {
	if (props.selected) return 'bg-surface-2.5'
	return props.index % 2 === 1 ? 'bg-surface-1.5' : 'bg-surface-2'
})
</script>

<template>
	<ContentCardItem
		:data-content-card-item="item.id"
		:project="item.project"
		:project-type="item.projectType"
		:project-link="item.projectLink"
		:version="item.version"
		:show-version="showVersion"
		:table-layout="layout"
		:enabled-for-column="enabledForColumn"
		:version-link="item.versionLink"
		:owner="item.owner"
		:source="item.source"
		:external="item.external"
		:external-file="item.externalFile"
		:override-file="item.overrideFile"
		:enabled="item.enabled"
		:locked="item.locked"
		:installing="item.installing"
		:install-progress="item.installProgress"
		:has-update="item.hasUpdate"
		:is-client-only="item.isClientOnly"
		:client-warning="item.clientWarning"
		:synced="item.synced"
		:sync-update-pending="item.syncUpdatePending"
		:hide-switch-version="item.hideSwitchVersion"
		:overflow-options="item.overflowOptions"
		:disabled="item.disabled"
		:disabled-tooltip="item.disabledTooltip"
		:toggle-disabled="item.toggleDisabled"
		:toggle-disabled-tooltip="item.toggleDisabledTooltip"
		:hide-toggle="item.hideToggle"
		:enabled-for="item.enabledFor"
		:embedded-icon="item.embeddedIcon"
		:show-checkbox="showSelection"
		:hide-delete="hideDelete || item.hideDelete"
		:hide-actions="hideActions"
		:selected="selected"
		:class="[
			backgroundClass,
			'border-0 border-t border-solid border-surface-4',
			highlighted ? 'outline outline-2 -outline-offset-2 outline-brand' : '',
			last && !flat ? 'rounded-b-[20px]' : '',
		]"
		@select="(val, event) => emit('select', item.id, index, val ?? false, event)"
		@update:enabled="(val) => emit('update:enabled', item.id, val)"
		@update:enabled-for="(side, val) => emit('update:enabled-for', item.id, side, val)"
		v-on="itemListeners"
	>
		<template v-if="slots.itemTitleBadges" #title-badges>
			<SlotRender :render="() => slots.itemTitleBadges?.({ item, index })" />
		</template>
		<template v-if="slots.itemButtonsLeft" #additionalButtonsLeft>
			<SlotRender :render="() => slots.itemButtonsLeft?.({ item, index })" />
		</template>
		<template v-if="slots.itemButtonsRight" #additionalButtonsRight>
			<SlotRender :render="() => slots.itemButtonsRight?.({ item, index })" />
		</template>
	</ContentCardItem>
</template>
