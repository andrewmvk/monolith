<template>
	<div v-if="compact" class="flex w-full max-w-[56rem] flex-col items-center gap-4">
		<EmptyState
			class="!py-0"
			type="empty-inbox"
			:heading="formatMessage(messages.emptyHeading)"
			:description="formatMessage(messages.emptyDescription)"
		>
			<template #actions>
				<Button type="colored" color="brand" size="lg" @click="onClickNewServer?.()">
					<PlusIcon aria-hidden="true" />
					{{ formatMessage(messages.newServerButton) }}
				</Button>
			</template>
		</EmptyState>
		<ul class="m-0 grid w-full list-none grid-cols-1 gap-6 p-0 px-6 sm:grid-cols-3">
			<li v-for="feature in features" :key="feature.key">
				<ServerListEmptyFeature v-bind="feature" />
			</li>
		</ul>
	</div>
	<div
		v-else
		class="flex w-full max-w-[56rem] h-full flex-col items-stretch justify-between gap-8 py-6"
	>
		<div class="flex w-full flex-wrap grow items-center justify-center gap-2">
			<div class="mx-auto flex w-full max-w-[20rem] flex-col items-start gap-8">
				<div class="flex flex-col gap-2">
					<div class="flex items-center gap-3">
						<h1 class="m-0 text-3xl font-semibold leading-9 text-contrast">
							{{ formatMessage(messages.modrinthHostingLabel) }}
						</h1>
					</div>
					<p class="m-0 text-base text-primary">
						{{ formatMessage(messages.noServersDescription) }}
					</p>
				</div>

				<div class="flex w-full flex-col gap-6">
					<ServerListEmptyFeature v-for="feature in features" :key="feature.key" v-bind="feature" />
				</div>

				<div class="flex flex-wrap items-center gap-4">
					<Button type="colored" color="brand" size="lg" @click="onClickNewServer?.()">
						<PlusIcon aria-hidden="true" />
						{{ formatMessage(messages.newServerButton) }}
					</Button>
					<AutoLink
						to="https://modrinth.com/hosting"
						target="_blank"
						class="flex items-center gap-1 hover:brightness-125 font-semibold"
					>
						{{ formatMessage(messages.learnMoreLink) }}
						<RightArrowIcon class="size-5 shrink-0" aria-hidden="true" />
					</AutoLink>
				</div>
			</div>

			<ServerListEmptyPreview />
		</div>

		<div v-if="!loggedIn" class="flex flex-col items-center gap-4 text-center">
			<p class="m-0 text-sm text-secondary">
				{{ formatMessage(messages.alreadyHaveServerLabel) }}
			</p>
			<Button @click="onClickSignIn?.()">
				<LogInIcon aria-hidden="true" />
				{{ formatMessage(messages.signInButton) }}
			</Button>
		</div>
	</div>
</template>

<script setup lang="ts">
import {
	GlobeIcon,
	LogInIcon,
	PackageOpenIcon,
	PlusIcon,
	RightArrowIcon,
	UsersIcon,
} from '@modrinth/assets'
import { computed } from 'vue'

import AutoLink from '#ui/components/base/AutoLink.vue'
import { Button } from '#ui/components/base/buttons'
import EmptyState from '#ui/components/base/EmptyState.vue'

import { defineMessages, useVIntl } from '../../../composables/i18n'
import ServerListEmptyFeature from './ServerListEmptyFeature.vue'
import ServerListEmptyPreview from './ServerListEmptyPreview.vue'

defineProps<{
	onClickNewServer?: () => void
	onClickSignIn?: () => void
	loggedIn?: boolean
	/**
	 * The empty state of a server list on a page that keeps its own header, where signing in and
	 * the Modrinth plans are reached from the new server modal: a short message with the benefits
	 * in a row, without the preview and the sign in prompt.
	 */
	compact?: boolean
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	modrinthHostingLabel: {
		id: 'servers.list-empty.modrinth-hosting-label',
		defaultMessage: 'Modrinth Hosting',
	},
	emptyHeading: {
		id: 'servers.list-empty.empty-heading',
		defaultMessage: 'No servers yet',
	},
	emptyDescription: {
		id: 'servers.list-empty.empty-description',
		defaultMessage: 'Connect your own server over SSH, or get a server hosted by Modrinth.',
	},
	noServersDescription: {
		id: 'servers.list-empty.no-servers-description',
		defaultMessage: 'Install mods, invite friends, and play together all from the Modrinth App.',
	},
	oneClickModInstallsTitle: {
		id: 'servers.list-empty.one-click-mod-installs-title',
		defaultMessage: 'One-click mod installs',
	},
	oneClickModInstallsDescription: {
		id: 'servers.list-empty.one-click-mod-installs-description',
		defaultMessage: 'Pick your favorite mods and we handle the rest.',
	},
	simpleSetupTitle: {
		id: 'servers.list-empty.simple-setup-title',
		defaultMessage: 'Simple setup',
	},
	simpleSetupDescription: {
		id: 'servers.list-empty.simple-setup-description',
		defaultMessage: 'Set up your server just like a single player world.',
	},
	playWithFriendsTitle: {
		id: 'servers.list-empty.play-with-friends-title',
		defaultMessage: 'Play with friends',
	},
	playWithFriendsDescription: {
		id: 'servers.list-empty.play-with-friends-description',
		defaultMessage: 'Invite friends to play your server with one-click play from the Modrinth App.',
	},
	newServerButton: {
		id: 'servers.list-empty.new-server-button',
		defaultMessage: 'New server',
	},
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

const features = computed(() => [
	{
		key: 'one-click-mod-installs',
		icon: PackageOpenIcon,
		title: formatMessage(messages.oneClickModInstallsTitle),
		description: formatMessage(messages.oneClickModInstallsDescription),
	},
	{
		key: 'simple-setup',
		icon: GlobeIcon,
		title: formatMessage(messages.simpleSetupTitle),
		description: formatMessage(messages.simpleSetupDescription),
	},
	{
		key: 'play-with-friends',
		icon: UsersIcon,
		title: formatMessage(messages.playWithFriendsTitle),
		description: formatMessage(messages.playWithFriendsDescription),
	},
])
</script>
