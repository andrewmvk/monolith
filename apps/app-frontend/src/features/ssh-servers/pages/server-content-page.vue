<template>
	<div class="flex flex-col gap-4">
		<SshConnectionProblem
			v-if="problem && server"
			:server="server"
			:error="problem"
			:retrying="contentQuery.isFetching.value"
			@retry="retry"
		/>
		<EmptyState
			v-else-if="server && !ready"
			type="empty"
			:heading="formatMessage(messages.setupHeading)"
			:description="formatMessage(messages.setupDescription)"
		>
			<template #actions>
				<Button
					type="colored"
					color="brand"
					size="lg"
					@click="serverPage.openSettings('installation')"
				>
					<SettingsIcon aria-hidden="true" />
					{{ formatMessage(messages.openSettings) }}
				</Button>
			</template>
		</EmptyState>
		<ReadyTransition v-else :pending="initialLoad">
			<template #skeleton>
				<ContentPageSkeleton :managed-content="!!server?.modpack" :bottom-padding="false" />
			</template>
			<ContentPageLayout :bottom-padding="false" :highlighted-item-id="highlightedItemId">
				<template #itemTitleBadges="{ item }">
					<PackChangeBadge :kinds="packChangesOf(item.id)" />
					<ContentRelationsBadge :relations="relationEntriesOf(item.id)" @reveal="reveal" />
				</template>
				<template #modals>
					<UnknownFileWarningModal
						ref="unknownFileModal"
						mode="mod"
						:file-name="unknownFileName"
						@cancel="cancelUnknownFile"
						@continue="continueUnknownFile"
					/>
					<ShareModal
						ref="shareModal"
						:share-title="formatMessage(messages.shareTitle)"
						:share-text="formatMessage(messages.shareText)"
						:open-in-new-tab="false"
					/>
					<ContentUpdaterModal
						v-if="updatingProject"
						ref="updaterModal"
						:versions="updatingProjectVersions"
						:current-game-version="currentGameVersion"
						:current-loader="currentLoader"
						:current-version-id="updatingProject.version?.id ?? ''"
						:is-app="false"
						:project-type="updatingProject.project_type"
						:project-icon-url="updatingProject.project.icon_url"
						:project-name="updatingProject.project.title ?? updatingProject.file_name"
						:loading="loadingVersions"
						:loading-changelog="loadingChangelog"
						:action-disabled="isBusy"
						:action-disabled-tooltip="busyMessage ?? undefined"
						@update="handleModalUpdate"
						@cancel="resetUpdateState"
						@version-select="handleVersionSelect"
						@version-hover="handleVersionHover"
					/>
				</template>
			</ContentPageLayout>
		</ReadyTransition>
		<ConfirmEnvironmentModal ref="environmentModal" :action-disabled="isBusy" />
		<ConfirmModal
			ref="confirmModal"
			:title="confirmationContent.title"
			:description="confirmationContent.description"
			:proceed-label="confirmationContent.proceedLabel"
			:proceed-icon="confirmationContent.proceedIcon"
			:danger="confirmationContent.danger"
			:markdown="false"
			:on-hide="hideConfirmation"
			@proceed="acceptConfirmation"
		>
			<div
				v-if="confirmationContent.requiredBy.length > 0 || confirmationContent.offered.length > 0"
				class="flex max-w-[35rem] flex-col gap-4"
			>
				<div v-if="confirmationContent.requiredBy.length > 0" class="flex flex-col gap-2">
					<p class="m-0 font-semibold leading-6 text-orange">
						{{ requiredByEnabledLabel(confirmationContent.requiredBy.length) }}
					</p>
					<div class="rounded-xl bg-surface-3 p-1">
						<ContentRelationsList :entries="confirmationContent.requiredBy" />
					</div>
				</div>
				<div v-if="confirmationContent.offered.length > 0" class="flex flex-col gap-2">
					<p class="m-0 font-semibold leading-6 text-contrast">
						{{
							formatMessage(messages.offeredLabel, { count: confirmationContent.offered.length })
						}}
					</p>
					<div class="rounded-xl bg-surface-3 p-1">
						<ContentRelationsList :entries="confirmationContent.offered" />
					</div>
					<Checkbox
						v-model="includeOfferedContent"
						:label="
							formatMessage(messages.offeredCheckbox, { count: confirmationContent.offered.length })
						"
					/>
				</div>
			</div>
		</ConfirmModal>
	</div>
</template>

<script setup lang="ts">
import { SettingsIcon } from '@modrinth/assets'
import {
	Button,
	Checkbox,
	ConfirmEnvironmentModal,
	ConfirmModal,
	ContentPageLayout,
	ContentPageSkeleton,
	ContentUpdaterModal,
	defineMessages,
	EmptyState,
	provideContentManager,
	ReadyTransition,
	ShareModal,
	UnknownFileWarningModal,
	useVIntl,
} from '@modrinth/ui'
import { computed, ref, watch } from 'vue'

import PackChangeBadge from '@/features/modpack-history/pack-change-badge.vue'
import ContentRelationsBadge from '@/shared/components/content-relations/content-relations-badge.vue'
import ContentRelationsList from '@/shared/components/content-relations/content-relations-list.vue'
import { useRelationText } from '@/shared/components/content-relations/use-relation-text'
import { useRevealContentRow } from '@/shared/components/content-relations/use-reveal-content-row'

import { useSshContentManager } from '../content/use-ssh-content-manager'
import SshConnectionProblem from '../files/connection-problem.vue'
import { useQueryConnectionProblem } from '../use-connection-problem'
import { injectSshServerPage } from './context'

const { formatMessage } = useVIntl()
const serverPage = injectSshServerPage()
const { server } = serverPage

const messages = defineMessages({
	setupHeading: {
		id: 'app.ssh-servers.content.setup-heading',
		defaultMessage: 'Set the loader and Minecraft version',
	},
	setupDescription: {
		id: 'app.ssh-servers.content.setup-description',
		defaultMessage:
			'Monolith needs to know which loader and Minecraft version this server runs to find compatible content, install it and check it for updates. Choose them in the installation settings.',
	},
	openSettings: {
		id: 'app.ssh-servers.content.open-settings',
		defaultMessage: 'Open installation settings',
	},
	shareTitle: {
		id: 'app.ssh-servers.content.share-title',
		defaultMessage: 'Sharing server content',
	},
	shareText: {
		id: 'app.ssh-servers.content.share-text',
		defaultMessage: "Check out the projects I'm using on my server!",
	},
	offeredLabel: {
		id: 'app.ssh-servers.content.change-sides-offered-label',
		defaultMessage:
			'{count, plural, one {# project is} other {# projects are}} no longer needed by anything else',
	},
	offeredCheckbox: {
		id: 'app.ssh-servers.content.change-sides-offered-checkbox',
		defaultMessage: 'Turn {count, plural, one {it} other {them}} off there too',
	},
})

const serverId = computed(() => server.value?.id ?? '')
const { requiredByEnabledLabel } = useRelationText()
const { highlightedItemId, reveal } = useRevealContentRow()

const {
	context,
	contentQuery,
	ready,
	environmentModal,
	confirmModal,
	confirmationContent,
	includeOfferedContent,
	relationEntriesOf,
	shareModal,
	unknownFileModal,
	updaterModal,
	unknownFileName,
	acceptConfirmation,
	hideConfirmation,
	cancelUnknownFile,
	continueUnknownFile,
	updatingProject,
	updatingProjectVersions,
	loadingVersions,
	loadingChangelog,
	currentGameVersion,
	currentLoader,
	isBusy,
	busyMessage,
	handleModalUpdate,
	handleVersionSelect,
	handleVersionHover,
	resetUpdateState,
	reload,
	packChangesOf,
} = useSshContentManager(serverId, () => server.value, {
	openInstallationSettings: () => serverPage.openSettings('installation'),
})
provideContentManager(context)

const { problem } = useQueryConnectionProblem(contentQuery, serverId)

function retry() {
	void contentQuery.refetch()
}

const initialLoad = ref(true)
watch(
	() => contentQuery.isLoading.value || !ready.value,
	(loading) => {
		if (!loading) initialLoad.value = false
	},
	{ immediate: true },
)

watch(
	() => [server.value?.loader, server.value?.game_version, server.value?.remote_root],
	() => void reload(),
)
</script>
