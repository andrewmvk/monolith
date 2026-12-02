<script setup lang="ts">
import type { Labrinth } from '@modrinth/api-client'
import {
	ChevronRightIcon,
	ExternalIcon,
	LogInIcon,
	ModrinthIcon,
	RightArrowIcon,
	ServerStackIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, ref, useSlots, useTemplateRef } from 'vue'

import AutoLink from '#ui/components/base/AutoLink.vue'
import { Button, IconButton } from '#ui/components/base/buttons'
import Tabs, { type TabsTab, type TabsValue } from '#ui/components/base/Tabs.vue'

import { defineMessages, useVIntl } from '../../composables/i18n'
import NewModal from '../modal/NewModal.vue'
import type { ServerBillingInterval } from './ModrinthServersPurchaseModal.vue'
import PlanSelector from './ServersPurchase0Plan.vue'

const props = withDefaults(
	defineProps<{
		availableProducts: Labrinth.Billing.Internal.Product[]
		currency: string
		loggedIn?: boolean
	}>(),
	{
		loggedIn: false,
	},
)

const emit = defineEmits<{
	(e: 'continue', payload: { interval: ServerBillingInterval; planId: string | null }): void
	(e: 'sign-in'): void
}>()

const slots = useSlots()
const { formatMessage } = useVIntl()

const messages = defineMessages({
	title: { id: 'servers.new-server-modal.title', defaultMessage: 'New server' },
	customTab: { id: 'servers.new-server-modal.custom-tab', defaultMessage: 'Custom server' },
	modrinthTab: { id: 'servers.new-server-modal.modrinth-tab', defaultMessage: 'Modrinth' },
	learnMoreLink: {
		id: 'servers.list-empty.learn-more-link',
		defaultMessage: 'Learn more',
	},
	alreadyHaveServerLabel: {
		id: 'servers.list-empty.already-have-server-label',
		defaultMessage: 'Already have a server?',
	},
	signInButton: {
		id: 'servers.list-empty.sign-in-button',
		defaultMessage: 'Sign in to Modrinth',
	},
})

type NewServerTab = 'custom' | 'modrinth'

/**
 * Tabs are shown when the host provides the `custom-server` slot. The tabbed content is capped at
 * the viewport minus the modal's margins and title bar, so only the tab body scrolls.
 */
const tabbed = computed(() => !!slots['custom-server'])
const tabs = computed<TabsTab[]>(() => [
	{ value: 'custom', label: formatMessage(messages.customTab), icon: ServerStackIcon },
	{ value: 'modrinth', label: formatMessage(messages.modrinthTab), icon: ModrinthIcon },
])
const activeTab = ref<NewServerTab>('custom')
const busy = ref(false)

const modal = useTemplateRef<InstanceType<typeof NewModal>>('modal')

const selectedPlan = ref<Labrinth.Billing.Internal.Product>()
const selectedInterval = ref<ServerBillingInterval>('quarterly')
const showSignInPrompt = ref(false)

const defaultPlan = computed<Labrinth.Billing.Internal.Product | undefined>(() => {
	return (
		props.availableProducts.find((p) => p?.metadata?.type === 'pyro' && p.metadata.ram === 6144) ??
		props.availableProducts.find((p) => p?.metadata?.type === 'pyro') ??
		props.availableProducts[0]
	)
})

function emitSelection() {
	emit('continue', {
		interval: selectedInterval.value,
		planId: selectedPlan.value?.id ?? null,
	})
}

function continueWithSelection() {
	if (!props.loggedIn) {
		showSignInPrompt.value = true
		return
	}

	emitSelection()
	modal.value?.hide()
}

function chooseCustom() {
	selectedPlan.value = undefined
}

function closeSignInPrompt() {
	showSignInPrompt.value = false
}

function continueToAuth() {
	emitSelection()
	closeSignInPrompt()
	modal.value?.hide()
}

function handleModalHide() {
	closeSignInPrompt()
	busy.value = false
}

function hideModal() {
	modal.value?.hide()
}

function setBusy(value: boolean) {
	busy.value = value
}

function switchTab(tab: TabsValue) {
	if (tab === activeTab.value) return
	closeSignInPrompt()
	void modal.value?.transitionContent(() => {
		activeTab.value = tab as NewServerTab
	})
}

function signIn() {
	modal.value?.hide()
	emit('sign-in')
}

function show(initialInterval?: ServerBillingInterval, initialPlanId?: string | null) {
	closeSignInPrompt()
	activeTab.value = tabbed.value ? 'custom' : 'modrinth'
	selectedInterval.value = initialInterval ?? 'quarterly'
	if (initialPlanId === null) {
		selectedPlan.value = undefined
	} else if (initialPlanId) {
		selectedPlan.value = props.availableProducts.find((product) => product.id === initialPlanId)
	} else {
		selectedPlan.value = defaultPlan.value
	}
	modal.value?.show()
}

defineExpose({
	show,
})
</script>

<template>
	<NewModal ref="modal" :on-hide="handleModalHide" :disable-close="busy" no-padding>
		<template #title>
			<span v-if="tabbed" class="text-2xl font-semibold text-contrast">
				{{ formatMessage(messages.title) }}
			</span>
			<div v-else class="flex items-center gap-1 font-bold text-secondary">
				<span class="text-contrast">Plan</span>
				<ChevronRightIcon class="h-5 w-5 text-secondary" stroke-width="3" />
				<span class=""> Region </span>
				<ChevronRightIcon class="h-5 w-5 text-secondary" stroke-width="3" />
				<span class=""> Payment method </span>
				<ChevronRightIcon class="h-5 w-5 text-secondary" stroke-width="3" />
				<span class=""> Review </span>
			</div>
		</template>
		<div
			class="relative max-w-full"
			:class="[
				tabbed && activeTab === 'custom' ? 'w-[35rem]' : 'w-[56rem]',
				{ 'flex max-h-[calc(100vh-7.5rem)] flex-col': tabbed },
			]"
		>
			<div
				v-if="tabbed"
				class="flex shrink-0 flex-wrap items-center justify-between gap-3 px-6 pb-5 pt-6"
			>
				<Tabs :value="activeTab" :tabs="tabs" :disabled="busy" @update:value="switchTab" />
				<AutoLink
					v-if="activeTab === 'modrinth'"
					to="https://modrinth.com/hosting"
					target="_blank"
					class="flex items-center gap-1 font-semibold hover:brightness-125"
				>
					{{ formatMessage(messages.learnMoreLink) }}
					<RightArrowIcon class="size-5 shrink-0" aria-hidden="true" />
				</AutoLink>
			</div>

			<div v-if="tabbed" v-show="activeTab === 'custom'" class="flex min-h-0 flex-1 flex-col">
				<slot name="custom-server" v-bind="{ hide: hideModal, setBusy }" />
			</div>

			<div
				v-if="!tabbed || activeTab === 'modrinth'"
				class="min-h-0 flex-1"
				:class="{ 'overflow-y-auto': tabbed }"
			>
				<div class="w-full" :class="tabbed ? 'px-6 pb-6 pt-1' : 'h-full p-6'">
					<PlanSelector
						v-model:plan="selectedPlan"
						v-model:interval="selectedInterval"
						:available-products="availableProducts"
						:currency="currency"
						@choose-custom="chooseCustom"
						@proceed="continueWithSelection"
					/>
				</div>

				<div
					v-if="tabbed && !loggedIn"
					class="flex flex-col items-center gap-4 px-6 pb-6 text-center"
				>
					<p class="m-0 text-sm text-secondary">
						{{ formatMessage(messages.alreadyHaveServerLabel) }}
					</p>
					<Button @click="signIn">
						<LogInIcon aria-hidden="true" />
						{{ formatMessage(messages.signInButton) }}
					</Button>
				</div>
			</div>

			<Transition
				enter-active-class="transition-opacity duration-150 ease-out"
				enter-from-class="opacity-0"
				enter-to-class="opacity-100"
				leave-active-class="transition-opacity duration-150 ease-in"
				leave-from-class="opacity-100"
				leave-to-class="opacity-0"
			>
				<div
					v-if="showSignInPrompt"
					class="pointer-events-auto absolute inset-0 z-20 bg-black/60"
					@click="closeSignInPrompt"
				/>
			</Transition>

			<Transition
				enter-active-class="transition-all duration-200 ease-out"
				enter-from-class="translate-y-4 opacity-0"
				enter-to-class="translate-y-0 opacity-100"
				leave-active-class="transition-all duration-150 ease-in"
				leave-from-class="translate-y-0 opacity-100"
				leave-to-class="translate-y-4 opacity-0"
			>
				<div
					v-if="showSignInPrompt"
					class="absolute inset-x-0 bottom-0 -m-px z-30 rounded-2xl border border-solid border-surface-5 bg-bg-raised p-6 shadow-2xl"
				>
					<div class="absolute right-4 top-4">
						<IconButton type="quiet" label="Close sign in prompt" @click="closeSignInPrompt">
							<XIcon />
						</IconButton>
					</div>

					<div class="mx-auto flex max-w-xl flex-col items-center gap-4 text-center">
						<div class="flex flex-col gap-2">
							<div class="font-semibold text-contrast">Sign in to continue your purchase</div>
							<div class="">You need a Modrinth account to add your billing details.</div>
						</div>
						<Button type="colored" color="brand" class="mt-2" @click="continueToAuth">
							Sign in or create an account
							<ExternalIcon class="size-4" />
						</Button>
					</div>
				</div>
			</Transition>
		</div>
	</NewModal>
</template>
