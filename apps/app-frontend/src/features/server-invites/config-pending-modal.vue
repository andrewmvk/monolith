<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header)"
		width="46rem"
		max-width="calc(100vw - 2rem)"
		scrollable
		no-padding
		:on-hide="handleHide"
	>
		<div class="flex flex-col gap-4 py-4">
			<p class="m-0 px-6 text-primary">{{ formatMessage(messages.description) }}</p>
			<p v-if="query.isPending.value" class="m-0 flex items-center gap-2 px-6 text-primary">
				<SpinnerIcon class="animate-spin" aria-hidden="true" />
				{{ formatMessage(messages.loading) }}
			</p>
			<p v-else-if="conflicts.length === 0" class="m-0 px-6 text-secondary">
				{{ formatMessage(messages.nothingToReview) }}
			</p>
			<UpdateChanges v-else v-model="choices" :configs="conflicts" />
		</div>

		<template #actions>
			<div class="flex justify-end gap-2">
				<Button type="outlined" class="!border" @click="modal?.hide()">
					<XIcon aria-hidden="true" />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button
					type="colored"
					color="brand"
					:disabled="conflicts.length === 0 || applying"
					@click="apply"
				>
					<SpinnerIcon v-if="applying" class="animate-spin" aria-hidden="true" />
					<CheckIcon v-else aria-hidden="true" />
					{{ formatMessage(messages.apply) }}
				</Button>
			</div>
		</template>
	</NewModal>
	<ConfigReplaceConfirm ref="replaceModal" :count="replacedFiles" @proceed="run" />
</template>

<script setup lang="ts">
import { CheckIcon, SpinnerIcon, XIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	defineMessages,
	injectNotificationManager,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, ref, watch } from 'vue'

import { toError } from '@/helpers/errors'
import { applyServerInviteConfig } from '@/platform/app-lib/server-invites/commands'

import {
	type ConfigChoice,
	configRequest,
	defaultConfigChoices,
	replacedCount,
} from './config-apply'
import ConfigReplaceConfirm from './config-replace-confirm.vue'
import { serverInviteConfigPlanQueryOptions, serverInviteKeys } from './queries'
import UpdateChanges from './update-changes.vue'

const props = defineProps<{ instanceId: string }>()

const { formatMessage } = useVIntl()
const { addNotification, handleError } = injectNotificationManager()
const queryClient = useQueryClient()

const modal = ref<InstanceType<typeof NewModal>>()
const replaceModal = ref<InstanceType<typeof ConfigReplaceConfirm>>()
const open = ref(false)
const applying = ref(false)
const choices = ref<Record<string, ConfigChoice>>({})

const query = useQuery(
	computed(() => ({
		...serverInviteConfigPlanQueryOptions(props.instanceId),
		enabled: open.value,
	})),
)

const plan = computed(() => query.data.value ?? undefined)
const conflicts = computed(() => plan.value?.changes.filter((change) => change.conflict) ?? [])
const replacedFiles = computed(() => replacedCount(plan.value, choices.value))

const messages = defineMessages({
	header: {
		id: 'server-invites.config.pending.header',
		defaultMessage: 'Config files waiting for you',
	},
	description: {
		id: 'server-invites.config.pending.description',
		defaultMessage:
			'The owner changed these files, but you edited them too, so Monolith left them alone. Choose which version to keep.',
	},
	loading: {
		id: 'server-invites.config.pending.loading',
		defaultMessage: 'Checking what the owner published…',
	},
	nothingToReview: {
		id: 'server-invites.config.pending.nothing',
		defaultMessage: 'Nothing is waiting for your choice anymore.',
	},
	apply: { id: 'server-invites.config.pending.apply', defaultMessage: 'Apply choices' },
	done: { id: 'server-invites.config.pending.done', defaultMessage: 'Config files updated' },
})

watch(plan, (value) => {
	choices.value = defaultConfigChoices(value)
})

watch(
	() => query.error.value,
	(error) => {
		if (!error) return
		handleError(toError(error))
		modal.value?.hide()
	},
)

function apply() {
	if (replacedFiles.value > 0) replaceModal.value?.show()
	else void run()
}

async function run() {
	if (!plan.value) return
	applying.value = true
	try {
		const request = configRequest(plan.value, choices.value)
		await applyServerInviteConfig(props.instanceId, request.bundle, request.choices)
		addNotification({ title: formatMessage(messages.done), text: '', type: 'success' })
		void queryClient.invalidateQueries({ queryKey: serverInviteKeys.all })
		modal.value?.hide()
	} catch (error) {
		handleError(toError(error))
	} finally {
		applying.value = false
	}
}

function handleHide() {
	open.value = false
	queryClient.removeQueries({ queryKey: serverInviteKeys.configPlan(props.instanceId) })
}

function show() {
	open.value = true
	modal.value?.show()
}

defineExpose({ show })
</script>
