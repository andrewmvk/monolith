<template>
	<NewModal
		ref="modal"
		:header="header"
		:fade="removing ? 'danger' : 'warning'"
		max-width="520px"
		:on-hide="handleHide"
	>
		<div class="flex flex-col gap-4">
			<p class="m-0 text-primary">{{ intro }}</p>

			<div
				v-if="removing && dependents.length > 0"
				role="radiogroup"
				:aria-label="formatMessage(messages.choiceLabel)"
				class="flex flex-col gap-2"
			>
				<LargeRadioButton
					:selected="removeChoice === 'disable'"
					class="!items-start"
					@select="removeChoice = 'disable'"
				>
					<span class="flex flex-col gap-0.5">
						<span class="text-contrast">{{ formatMessage(messages.keepDisabledTitle) }}</span>
						<span class="text-sm font-normal text-secondary">
							{{ formatMessage(messages.keepDisabledDescription) }}
						</span>
					</span>
				</LargeRadioButton>
				<LargeRadioButton
					:selected="removeChoice === 'remove'"
					class="!items-start"
					@select="removeChoice = 'remove'"
				>
					<span class="flex flex-col gap-0.5">
						<span class="text-contrast">{{ formatMessage(messages.removeThemTitle) }}</span>
						<span class="text-sm font-normal text-secondary">
							{{ formatMessage(messages.removeThemDescription) }}
						</span>
					</span>
				</LargeRadioButton>
			</div>

			<section class="flex flex-col gap-2">
				<span class="text-sm font-semibold text-secondary">
					{{ formatMessage(messages.affectedLabel, { count: rows.length }) }}
				</span>
				<ul
					role="list"
					class="m-0 flex max-h-[240px] list-none flex-col overflow-y-auto rounded-xl border border-solid border-surface-5 bg-surface-2 p-0"
				>
					<li
						v-for="row in rows"
						:key="row.item.id"
						class="flex items-center gap-3 border-0 border-t border-solid border-surface-4 px-3 py-2 first:border-t-0"
					>
						<Avatar
							:src="row.item.project.icon_url"
							:alt="row.item.project.title"
							:tint-by="row.item.project.id"
							size="32px"
							no-shadow
						/>
						<span class="flex min-w-0 flex-1 flex-col">
							<span class="truncate font-medium text-contrast">{{ row.item.project.title }}</span>
							<span class="truncate text-xs text-secondary">{{ row.reason }}</span>
						</span>
						<span
							class="shrink-0 rounded-full border border-solid px-2 py-0.5 text-xs font-semibold"
							:class="
								row.outcome === 'remove'
									? 'border-red bg-highlight-red text-red'
									: 'border-orange bg-highlight-orange text-orange'
							"
						>
							{{
								formatMessage(row.outcome === 'remove' ? messages.willRemove : messages.willDisable)
							}}
						</span>
					</li>
				</ul>
			</section>
		</div>

		<template #actions>
			<div class="flex flex-wrap justify-end gap-2">
				<Button type="outlined" class="!border !border-surface-5" @click="hide">
					<XIcon aria-hidden="true" />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button
					v-tooltip="actionDisabled ? actionDisabledTooltip : undefined"
					type="colored"
					:color="removing ? 'red' : 'orange'"
					:disabled="actionDisabled"
					@click="confirm"
				>
					<TrashIcon v-if="removing" aria-hidden="true" />
					<SlashIcon v-else aria-hidden="true" />
					{{ confirmLabel }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>

<script setup lang="ts">
import { SlashIcon, TrashIcon, XIcon } from '@modrinth/assets'
import { computed, ref } from 'vue'

import Avatar from '#ui/components/base/Avatar.vue'
import { Button } from '#ui/components/base/buttons'
import LargeRadioButton from '#ui/components/base/LargeRadioButton.vue'
import NewModal from '#ui/components/modal/NewModal.vue'
import { defineMessages, useVIntl } from '#ui/composables/i18n'
import { commonMessages } from '#ui/utils/common-messages'

import type { ContentCardTableItem } from '../../types'

/** What the person picked: go on with the change, remove the related content, or only switch it off. */
export type ContentDependencyChainChoice = 'confirm' | 'remove' | 'disable'

const props = withDefaults(
	defineProps<{
		mode: 'disable' | 'remove'
		items?: ContentCardTableItem[]
		dependents?: ContentCardTableItem[]
		orphans?: ContentCardTableItem[]
		actionDisabled?: boolean
		actionDisabledTooltip?: string
	}>(),
	{
		items: () => [],
		dependents: () => [],
		orphans: () => [],
		actionDisabled: false,
		actionDisabledTooltip: undefined,
	},
)

const emit = defineEmits<{
	choose: [choice: ContentDependencyChainChoice]
	closed: []
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	disableHeader: {
		id: 'content.dependency-chain.disable-header-named',
		defaultMessage: 'Disable {count, plural, one {{name}} other {# items}}',
	},
	removeHeader: {
		id: 'content.dependency-chain.remove-header-named',
		defaultMessage: 'Remove {count, plural, one {{name}} other {# items}}',
	},
	disableIntro: {
		id: 'content.dependency-chain.disable-intro',
		defaultMessage:
			'Other content depends on what you are disabling, or is only there because of it. It is switched off too so nothing is left without what it needs.',
	},
	removeIntro: {
		id: 'content.dependency-chain.remove-intro',
		defaultMessage: 'Other content depends on what you are removing. Choose what happens to it.',
	},
	orphansIntro: {
		id: 'content.dependency-chain.orphans-intro',
		defaultMessage:
			'Other content is only there because of what you are removing. It is switched off.',
	},
	choiceLabel: {
		id: 'content.dependency-chain.choice-label',
		defaultMessage: 'What to do with the content that depends on it',
	},
	keepDisabledTitle: {
		id: 'content.dependency-chain.keep-disabled-title',
		defaultMessage: 'Keep it, switched off',
	},
	keepDisabledDescription: {
		id: 'content.dependency-chain.keep-disabled-description',
		defaultMessage: 'It stays installed but disabled.',
	},
	removeThemTitle: {
		id: 'content.dependency-chain.remove-them-title',
		defaultMessage: 'Remove it too',
	},
	removeThemDescription: {
		id: 'content.dependency-chain.remove-them-description',
		defaultMessage: 'It is deleted along with what you are removing.',
	},
	affectedLabel: {
		id: 'content.dependency-chain.affected-label',
		defaultMessage: 'Also affected ({count, number})',
	},
	dependentReason: {
		id: 'content.dependency-chain.dependent-reason',
		defaultMessage: 'Depends on it',
	},
	orphanReason: {
		id: 'content.dependency-chain.orphan-reason',
		defaultMessage: 'Nothing else needs it',
	},
	willDisable: { id: 'content.dependency-chain.will-disable', defaultMessage: 'Disabled' },
	willRemove: { id: 'content.dependency-chain.will-remove', defaultMessage: 'Removed' },
	disableConfirm: {
		id: 'content.dependency-chain.disable-confirm',
		defaultMessage: 'Disable {count, number} {count, plural, one {item} other {items}}',
	},
	removeConfirm: {
		id: 'content.dependency-chain.remove-confirm',
		defaultMessage: 'Remove {count, number} {count, plural, one {item} other {items}}',
	},
	removeAndDisableConfirm: {
		id: 'content.dependency-chain.remove-and-disable-confirm',
		defaultMessage: 'Remove and disable',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const removing = computed(() => props.mode === 'remove')
const removeChoice = ref<'remove' | 'disable'>('disable')
let chosen = false

const header = computed(() =>
	formatMessage(removing.value ? messages.removeHeader : messages.disableHeader, {
		count: props.items.length,
		name: props.items[0]?.project.title ?? '',
	}),
)

const intro = computed(() => {
	if (!removing.value) return formatMessage(messages.disableIntro)
	return formatMessage(props.dependents.length > 0 ? messages.removeIntro : messages.orphansIntro)
})

/** Each affected item with what will happen to it, which follows the choice while removing. */
const rows = computed(() => [
	...props.dependents.map((item) => ({
		item,
		reason: formatMessage(messages.dependentReason),
		outcome:
			removing.value && removeChoice.value === 'remove'
				? ('remove' as const)
				: ('disable' as const),
	})),
	...props.orphans.map((item) => ({
		item,
		reason: formatMessage(messages.orphanReason),
		outcome: 'disable' as const,
	})),
])

const confirmLabel = computed(() => {
	if (!removing.value) {
		return formatMessage(messages.disableConfirm, { count: props.items.length + rows.value.length })
	}
	if (props.dependents.length > 0 && removeChoice.value === 'remove') {
		return formatMessage(messages.removeConfirm, {
			count: props.items.length + props.dependents.length,
		})
	}
	return formatMessage(messages.removeAndDisableConfirm)
})

function show() {
	chosen = false
	removeChoice.value = 'disable'
	modal.value?.show()
}

function hide() {
	modal.value?.hide()
}

function confirm() {
	if (props.actionDisabled) return
	chosen = true
	emit('choose', removing.value && props.dependents.length > 0 ? removeChoice.value : 'confirm')
	modal.value?.hide()
}

function handleHide() {
	if (!chosen) emit('closed')
}

defineExpose({ show, hide })
</script>
