<script setup lang="ts">
import type { Archon } from '@modrinth/api-client'
import { onMounted, ref } from 'vue'

import { useScrollIndicator } from '../../../composables/scroll-indicator'
import BackupItem from './BackupItem.vue'

defineProps<{
	backups: Archon.BackupsQueue.v1.BackupQueueBackup[]
	label: string
}>()

const listRef = ref<HTMLElement | null>(null)
const { maskStyle, checkScrollState, forceCheck } = useScrollIndicator(listRef)

onMounted(forceCheck)
</script>

<template>
	<div class="flex min-w-0 flex-col gap-2">
		<span class="font-semibold text-contrast">{{ label }}</span>
		<div class="relative">
			<div
				ref="listRef"
				class="scroll-mask-y flex max-h-[240px] flex-col gap-2 overflow-y-auto"
				:style="maskStyle"
				@scroll="checkScrollState"
			>
				<BackupItem v-for="backup in backups" :key="backup.id" :backup="backup" />
			</div>
		</div>
	</div>
</template>
