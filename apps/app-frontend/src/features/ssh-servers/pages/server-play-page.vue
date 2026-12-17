<template>
	<div v-if="server" class="relative flex flex-col gap-6">
		<ServerPlayCard
			:address="server.join_address ?? ''"
			:disabled="!canPlay"
			:pending-action="pending"
			:play-title="formatMessage(messages.playTitle)"
			:play-description="formatMessage(messages.playDescription)"
			:launcher-title="formatMessage(messages.shareTitle)"
			:launcher-description="formatMessage(messages.shareDescription)"
			:download-label="formatMessage(messages.shareButton)"
			@play="play(server)"
			@download="share(server)"
		/>

		<section class="flex flex-col gap-4">
			<h1 class="m-0 font-display text-lg font-semibold text-contrast">
				{{ formatMessage(messages.updatesTitle) }}
			</h1>
			<div class="grid gap-4 md:grid-cols-3">
				<ServerStatCard
					:title="formatMessage(messages.publishedTitle)"
					:icon="UploadIcon"
					:value="publishedLabel"
					:secondary="formatMessage(messages.publishedDescription)"
				/>
				<ServerStatCard
					:title="formatMessage(messages.currentTitle)"
					:icon="HistoryIcon"
					:value="`r${state?.content_revision ?? 0}`"
					:secondary="pendingLabel"
				/>
				<ServerStatCard
					:title="formatMessage(messages.configTitle)"
					:icon="FileCogIcon"
					:value="formatMessage(messages.configValue, { count: state?.config_selected ?? 0 })"
					:secondary="configLabel"
				>
					<Button type="outlined" :disabled="busy" @click="configModal?.show()">
						{{ formatMessage(messages.configReview) }}
					</Button>
				</ServerStatCard>
			</div>

			<div class="flex flex-col gap-2 md:flex-row md:items-center">
				<Button
					v-tooltip="pushTooltip"
					type="colored"
					color="brand"
					size="lg"
					:disabled="!canPush"
					@click="publish(server)"
				>
					<SpinnerIcon v-if="pending === 'push'" class="animate-spin" aria-hidden="true" />
					<UploadIcon v-else aria-hidden="true" />
					{{ formatMessage(messages.pushButton) }}
				</Button>
			</div>
			<p v-if="state && !state.service_configured" class="m-0 text-sm text-secondary">
				{{ formatMessage(messages.serviceMissing) }}
			</p>
		</section>
		<ConfigFilesModal ref="configModal" :server-id="server.id" />
	</div>
</template>

<script setup lang="ts">
import { FileCogIcon, HistoryIcon, SpinnerIcon, UploadIcon } from '@modrinth/assets'
import { Button, defineMessages, ServerPlayCard, ServerStatCard, useVIntl } from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, ref } from 'vue'

import { serverInviteStateQueryOptions } from '@/features/server-invites/queries'

import ConfigFilesModal from '../play/config-files-modal.vue'
import { useSshServerPlay } from '../play/use-ssh-server-play'
import { injectSshServerPage } from './context'

const { formatMessage } = useVIntl()
const { server } = injectSshServerPage()
const { pending, play, share, push } = useSshServerPlay()
const configModal = ref<InstanceType<typeof ConfigFilesModal>>()

const messages = defineMessages({
	playTitle: { id: 'app.ssh-servers.play.play-title', defaultMessage: 'Play on this server' },
	playDescription: {
		id: 'app.ssh-servers.play.play-description',
		defaultMessage:
			'Monolith keeps an instance of this server with the content players need, updates it when the server changes, and joins the server for you.',
	},
	shareTitle: { id: 'app.ssh-servers.play.share-title', defaultMessage: 'Invite players' },
	shareDescription: {
		id: 'app.ssh-servers.play.share-description',
		defaultMessage:
			'An invite is a modpack file with only the content players need. They open it in Monolith to join, or in another launcher and add the server address in-game.',
	},
	shareButton: { id: 'app.ssh-servers.play.share-button', defaultMessage: 'Share with players' },
	updatesTitle: { id: 'app.ssh-servers.play.updates-title', defaultMessage: 'Updates' },
	publishedTitle: { id: 'app.ssh-servers.play.published-title', defaultMessage: 'Published' },
	publishedDescription: {
		id: 'app.ssh-servers.play.published-description',
		defaultMessage: 'what players get',
	},
	notPublished: { id: 'app.ssh-servers.play.not-published', defaultMessage: 'Nothing yet' },
	currentTitle: { id: 'app.ssh-servers.play.current-title', defaultMessage: 'Server now' },
	pending: {
		id: 'app.ssh-servers.play.pending',
		defaultMessage: 'has changes players do not have yet',
	},
	upToDate: { id: 'app.ssh-servers.play.up-to-date', defaultMessage: 'players are up to date' },
	pushButton: { id: 'app.ssh-servers.play.push-button', defaultMessage: 'Push update' },
	serviceMissing: {
		id: 'app.ssh-servers.play.service-missing',
		defaultMessage:
			'This build of Monolith has no update service set up, so updates cannot be published.',
	},
	configTitle: { id: 'app.ssh-servers.play.config.title', defaultMessage: 'Config files' },
	configValue: {
		id: 'app.ssh-servers.play.config.value',
		defaultMessage: '{count, plural, one {# file} other {# files}}',
	},
	configNotReviewed: {
		id: 'app.ssh-servers.play.config.not-reviewed',
		defaultMessage: 'Not reviewed yet',
	},
	configPublished: {
		id: 'app.ssh-servers.play.config.published-with-updates',
		defaultMessage: 'go out with each update',
	},
	configReview: {
		id: 'app.ssh-servers.play.config.review-button',
		defaultMessage: 'Review config files',
	},
	needsAddress: {
		id: 'app.ssh-servers.play.needs-address',
		defaultMessage: 'Set the address players join with in the settings of this server',
	},
})

const stateQuery = useQuery(
	computed(() => ({
		...serverInviteStateQueryOptions(server.value?.id ?? ''),
		enabled: !!server.value,
	})),
)
const state = computed(() => stateQuery.data.value)

const hasVersion = computed(() => !!server.value?.game_version && !!server.value?.join_address)
const busy = computed(() => !!pending.value)
const canPlay = computed(() => hasVersion.value && !busy.value)
const canPush = computed(() => hasVersion.value && !!state.value?.service_configured && !busy.value)
const publishedLabel = computed(() =>
	state.value?.published_revision == null
		? formatMessage(messages.notPublished)
		: `r${state.value.published_revision}`,
)
const hasPendingChanges = computed(
	() => (state.value?.content_revision ?? 0) > (state.value?.published_revision ?? -1),
)
const pendingLabel = computed(() =>
	formatMessage(hasPendingChanges.value ? messages.pending : messages.upToDate),
)
const configLabel = computed(() =>
	formatMessage(
		state.value?.config_reviewed ? messages.configPublished : messages.configNotReviewed,
	),
)
const pushTooltip = computed(() =>
	hasVersion.value ? undefined : formatMessage(messages.needsAddress),
)

async function publish(target: NonNullable<typeof server.value>) {
	const result = await push(target)
	if (result === 'review-required') {
		configModal.value?.show({ onSaved: () => void publish(target) })
	}
}
</script>
