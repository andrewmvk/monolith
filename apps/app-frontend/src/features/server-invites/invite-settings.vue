<script setup lang="ts">
import { RefreshCwIcon, SpinnerIcon } from '@modrinth/assets'
import { Button, defineMessages, injectNotificationManager, Toggle, useVIntl } from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, ref } from 'vue'

import { injectInstanceSettings } from '@/features/instances/settings-modal/instance-settings-context'
import { toError } from '@/helpers/errors'
import { setServerInviteAutoUpdate } from '@/platform/app-lib/server-invites/commands'

import ConfigPendingModal from './config-pending-modal.vue'
import { injectServerInvites } from './context'
import { serverInviteKeys, serverInviteLinkQueryOptions } from './queries'

const { instance } = injectInstanceSettings()
const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const serverInvites = injectServerInvites()
const queryClient = useQueryClient()

const messages = defineMessages({
	intro: {
		id: 'server-invites.settings.description',
		defaultMessage:
			'This instance was made from an invite to {server}. Monolith looks for updates from the owner when you press Play.',
	},
	automatic: {
		id: 'server-invites.settings.automatic',
		defaultMessage: 'Install updates automatically',
	},
	automaticDescription: {
		id: 'server-invites.settings.automatic-description',
		defaultMessage:
			'When off, you are shown what an update changes and choose whether to install it.',
	},
	checkForUpdates: {
		id: 'instance.action.check-for-updates',
		defaultMessage: 'Check for updates',
	},
	pendingTitle: {
		id: 'server-invites.settings.config-pending',
		defaultMessage: 'Config files waiting for you',
	},
	pendingDescription: {
		id: 'server-invites.settings.config-pending-description',
		defaultMessage:
			'These config files from the owner are not applied yet: you edited them, or they could not be downloaded.',
	},
	pendingReview: {
		id: 'server-invites.settings.config-pending-review',
		defaultMessage: 'Review files',
	},
})

const pendingModal = ref<InstanceType<typeof ConfigPendingModal>>()

const checking = computed(() => serverInvites.isChecking(instance.value.id))

const linkQuery = useQuery(computed(() => serverInviteLinkQueryOptions(instance.value.id)))
const link = computed(() => linkQuery.data.value ?? undefined)

async function setAutomatic(value: boolean) {
	try {
		await setServerInviteAutoUpdate(instance.value.id, value)
	} catch (error) {
		handleError(toError(error))
	} finally {
		await queryClient.invalidateQueries({ queryKey: serverInviteKeys.all })
	}
}
</script>

<template>
	<div class="flex flex-col gap-6">
		<p class="m-0 text-secondary">
			{{ formatMessage(messages.intro, { server: link?.server_name ?? instance.name }) }}
		</p>
		<div>
			<Button
				type="outlined"
				:disabled="!link?.service_id || checking"
				@click="serverInvites.checkForUpdate(instance.id)"
			>
				<SpinnerIcon v-if="checking" class="animate-spin" aria-hidden="true" />
				<RefreshCwIcon v-else aria-hidden="true" />
				{{ formatMessage(messages.checkForUpdates) }}
			</Button>
		</div>
		<div class="flex items-center justify-between gap-6">
			<div class="flex flex-col gap-1">
				<h2 class="m-0 text-base font-medium text-contrast">
					{{ formatMessage(messages.automatic) }}
				</h2>
				<span class="text-sm text-secondary">{{
					formatMessage(messages.automaticDescription)
				}}</span>
			</div>
			<Toggle
				id="invite-auto-update"
				:model-value="link?.auto_update ?? false"
				:disabled="!link"
				@update:model-value="setAutomatic"
			/>
		</div>
		<div v-if="link && link.config_pending.length > 0" class="flex flex-col gap-2">
			<h2 class="m-0 text-base font-medium text-contrast">
				{{ formatMessage(messages.pendingTitle) }}
			</h2>
			<span class="text-sm text-secondary">{{ formatMessage(messages.pendingDescription) }}</span>
			<ul class="m-0 max-h-40 list-none overflow-y-auto p-0 font-mono text-sm text-primary">
				<li v-for="path in link.config_pending" :key="path" class="break-all py-0.5">
					{{ path }}
				</li>
			</ul>
			<div>
				<Button type="outlined" @click="pendingModal?.show()">
					{{ formatMessage(messages.pendingReview) }}
				</Button>
			</div>
		</div>
		<ConfigPendingModal ref="pendingModal" :instance-id="instance.id" />
	</div>
</template>
