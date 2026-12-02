<script setup lang="ts">
import { ChevronRightIcon } from '@modrinth/assets'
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
import { computed, h, nextTick, ref } from 'vue'

import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

import ConnectionFields from '../fields/connection-fields.vue'
import InstallationSettings from '../installation/installation-settings.vue'
import { provideSshServerForm, useSshServerForm } from '../server-form'
import { provideSshServerSettings } from './context'
import GeneralSettings from './general-settings.vue'
import { useSshPropertiesSource } from './use-ssh-properties-source'

const props = defineProps<{
	server: SshServer
}>()

const { formatMessage } = useVIntl()

const tabbedModal = ref<InstanceType<typeof TabbedModal> | null>(null)
const form = useSshServerForm(() => props.server)
provideSshServerForm(form)
provideSshServerSettings({ closeModal: hide })

/** The tabs of the hosting settings that apply to a server reached over SSH, in their order. */
const TAB_IDS = [
	'general',
	'installation',
	'properties',
	'advanced',
] as const satisfies ServerSettingsTabId[]
type SshSettingsTabId = (typeof TAB_IDS)[number]

const AdvancedSettings = () => h(ConnectionFields, { framed: true })
const InstallationTab = () => h(InstallationSettings, { server: props.server })
const tabContent = {
	general: GeneralSettings,
	installation: InstallationTab,
	properties: ServerSettingsPropertiesPage,
	advanced: AdvancedSettings,
}

const saveBannerTarget = ref<HTMLElement | null>(null)
const saveBannerShown = ref(false)
const onPropertiesTab = computed(
	() => tabbedModal.value?.selectedTab === TAB_IDS.indexOf('properties'),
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

const tabs: TabbedModalTab[] = TAB_IDS.map((id) => {
	const definition = serverSettingsTabDefinitions.find((tab) => tab.id === id)!
	return {
		name: defineMessage({
			id: `server.settings.tabs.${id}`,
			defaultMessage: definition.label,
		}),
		icon: definition.icon,
		content: tabContent[id],
	}
})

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
	tabbedModal.value?.setTab(TAB_IDS.indexOf(id))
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
			<span class="flex items-center gap-2 text-lg font-semibold text-primary">
				{{ server.name }} <ChevronRightIcon />
				<span class="font-extrabold text-contrast">{{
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
