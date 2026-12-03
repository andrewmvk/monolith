<script setup lang="ts">
import { useVIntl } from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed } from 'vue'

import CustomizationsSettings from '@/features/modpack-history/customizations-settings.vue'
import { undoMessages } from '@/features/modpack-history/undo-messages'
import { useInstanceRunning } from '@/features/modpack-history/use-instance-running'
import { serverInviteLinkQueryOptions } from '@/features/server-invites/queries'
import type { ModpackOwner } from '@/platform/app-lib/modpack-history/types'

import { injectInstanceSettings } from './instance-settings-context'

const { instance } = injectInstanceSettings()
const { formatMessage } = useVIntl()

const owner = computed<ModpackOwner>(() => ({ kind: 'instance', id: instance.value.id }))
const inviteLinkQuery = useQuery(computed(() => serverInviteLinkQueryOptions(instance.value.id)))
const running = useInstanceRunning(() => instance.value.id)
</script>

<template>
	<CustomizationsSettings
		:owner="owner"
		:owner-name="instance.name"
		:automatic-updates="!inviteLinkQuery.data.value"
		:undo-blocked-reason="running ? formatMessage(undoMessages.instanceRunning) : null"
	/>
</template>
