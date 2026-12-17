<script setup lang="ts">
import { ChevronRightIcon, HistoryIcon } from '@modrinth/assets'
import {
	commonMessages,
	defineMessage,
	provideServerPropertiesSource,
	provideServerSettings,
	ServerSettingsPropertiesPage,
	serverSettingsTabDefinitions,
	type ServerSettingsTabId,
	TabbedModal,
	type TabbedModalTab,
	UnsavedChangesPopup,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, h, nextTick, ref } from 'vue'

import CustomizationsSettings from '@/features/modpack-history/customizations-settings.vue'
import { storedModpackHistoryQueryOptions } from '@/features/modpack-history/queries'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import ConnectionFields from '../fields/connection-fields.vue'
import InstallationSettings from '../installation/installation-settings.vue'
import { provideSshServerForm, useSshServerForm } from '../server-form'
import GeneralSettings from './general-settings.vue'
import { useSshPropertiesSource } from './use-ssh-properties-source'

const props = defineProps<{
	server: SshServer
}>()

const { formatMessage } = useVIntl()

const tabbedModal = ref<InstanceType<typeof TabbedModal> | null>(null)
const form = useSshServerForm(() => props.server)
provideSshServerForm(form)

/** The tabs of the hosting settings that apply to a server reached over SSH, in their order. */
const TAB_IDS = ['general', 'installation', 'customizations', 'properties', 'advanced'] as const
type SshSettingsTabId = (typeof TAB_IDS)[number]
type SharedTabId = Extract<SshSettingsTabId, ServerSettingsTabId>

const AdvancedSettings = () => h(ConnectionFields, { framed: true })
const InstallationTab = () => h(InstallationSettings, { server: props.server })
const CustomizationsTab = () =>
	h(CustomizationsSettings, {
		owner: { kind: 'ssh_server', id: props.server.id },
		ownerName: props.server.name,
	})
const tabContent = {
	general: GeneralSettings,
	installation: InstallationTab,
	customizations: CustomizationsTab,
	properties: ServerSettingsPropertiesPage,
	advanced: AdvancedSettings,
}

const historyQuery = useQuery(
	computed(() => storedModpackHistoryQueryOptions({ kind: 'ssh_server', id: props.server.id })),
)
const customizationsShown = computed(() => {
	const stored = historyQuery.data.value
	if (!historyQuery.isSuccess.value || !stored) return false
	return !!props.server.modpack || !!stored.current
})
const shownTabIds = computed(() =>
	TAB_IDS.filter((id) => id !== 'customizations' || customizationsShown.value),
)

const saveBannerTarget = ref<HTMLElement | null>(null)
const saveBannerShown = ref(false)
const onPropertiesTab = computed(
	() => tabbedModal.value?.selectedTab === shownTabIds.value.indexOf('properties'),
)
const floatingActionBarShown = computed(() =>
	onPropertiesTab.value ? saveBannerShown.value : form.isDirty.value || form.submitting.value,
)

provideServerPropertiesSource(useSshPropertiesSource(() => props.server))
provideServerSettings({
	siteUrl: ref('https://modrinth.com'),
	isApp: ref(true),
	currentUserId: ref(null),
	currentUserRole: ref(null),
	browseModpacks: () => {},
	closeModal: hide,
	saveBanner: { target: saveBannerTarget, shown: saveBannerShown },
})

function sharedTab(id: SharedTabId): TabbedModalTab {
	const definition = serverSettingsTabDefinitions.find((tab) => tab.id === id)!
	return {
		name: defineMessage({
			id: `server.settings.tabs.${id}`,
			defaultMessage: definition.label,
		}),
		icon: definition.icon,
		content: tabContent[id],
	}
}

const tabs = computed<TabbedModalTab[]>(() =>
	TAB_IDS.map((id) =>
		id === 'customizations'
			? {
					name: defineMessage({
						id: 'app.ssh-servers.settings.tabs.customizations',
						defaultMessage: 'Customizations',
					}),
					icon: HistoryIcon,
					content: tabContent[id],
					shown: customizationsShown.value,
				}
			: sharedTab(id),
	),
)

const detailsErrorKeys = ['name', 'joinAddress', 'remoteRoot'] as const

function showTabWithProblem() {
	const inDetails = detailsErrorKeys.some((key) => form.errors[key])
	nextTick(() => setTab(inDetails ? 'general' : 'advanced'))
}

/**
 * Closes after a successful save. The close guard refuses while a save is still running, so the
 * modal is only hidden once saving has finished.
 */
async function save() {
	const saved = await form.submit()
	if (saved) {
		hide()
		return
	}
	showTabWithProblem()
}

function setTab(id: SshSettingsTabId) {
	tabbedModal.value?.setTab(shownTabIds.value.indexOf(id))
}

function show(tab: SshSettingsTabId = 'general') {
	form.load()
	tabbedModal.value?.show()
	nextTick(() => setTab(tab))
}

function hide() {
	tabbedModal.value?.hide()
}

defineExpose({ show, hide })
</script>
<template>
	<TabbedModal
		ref="tabbedModal"
		:tabs="tabs"
		:before-hide="() => !form.submitting.value"
		:floating-action-bar-shown="floatingActionBarShown"
		max-width="928px"
		width="928px"
	>
		<template #title>
			<span class="flex items-center gap-2 font-display text-lg font-semibold text-primary">
				{{ server.name }} <ChevronRightIcon />
				<span class="font-semibold text-contrast">{{
					formatMessage(commonMessages.settingsLabel)
				}}</span>
			</span>
		</template>
		<template #floating-action-bar>
			<div v-show="onPropertiesTab" ref="saveBannerTarget" />
			<UnsavedChangesPopup
				v-if="!onPropertiesTab"
				:original="{ changed: false }"
				:modified="{ changed: form.isDirty.value }"
				:saving="form.submitting.value"
				inline
				@reset="form.load"
				@save="save"
			/>
		</template>
	</TabbedModal>
</template>
