<template>
	<div v-if="groups.length > 0" class="@container flex flex-col gap-3 px-6">
		<ChangeGroupCard v-for="group in groups" :key="group.id" v-model="choices" :group="group" />
	</div>
</template>

<script setup lang="ts">
import { computed } from 'vue'

import type { ConfigChange, InviteDiff } from '@/platform/app-lib/server-invites/types'

import ChangeGroupCard from './change-group.vue'
import { buildChangeGroups } from './change-groups'
import type { ConfigChoice } from './config-apply'

const props = withDefaults(
	defineProps<{
		diffs?: InviteDiff[]
		configs: ConfigChange[]
	}>(),
	{ diffs: () => [] },
)

const choices = defineModel<Record<string, ConfigChoice>>({ required: true })

const groups = computed(() => buildChangeGroups(props.diffs, props.configs))
</script>
