<script setup lang="ts">
import { DownloadIcon, HeartIcon } from '@modrinth/assets'
import { capitalizeString } from '@modrinth/utils'

import { useCompactNumber, useVIntl } from '../../../composables'
import { commonMessages } from '../../../utils'

const { formatMessage } = useVIntl()
const { formatCompactNumber } = useCompactNumber()

defineProps<{
	downloads?: number
	followers?: number
}>()
</script>

<template>
	<div
		v-if="downloads !== undefined"
		v-tooltip="
			capitalizeString(
				formatMessage(commonMessages.projectDownloads, {
					count: downloads,
				}),
			)
		"
		class="flex min-w-0 items-center gap-1.5 trim-text-box smart-clickable:allow-pointer-events"
	>
		<DownloadIcon class="size-4 shrink-0" />
		<span class="truncate font-medium tabular-nums">
			{{ formatCompactNumber(downloads) }}
		</span>
	</div>
	<div
		v-if="followers !== undefined"
		v-tooltip="
			capitalizeString(
				formatMessage(commonMessages.projectFollowers, {
					count: followers,
				}),
			)
		"
		class="flex min-w-0 items-center gap-1.5 trim-text-box smart-clickable:allow-pointer-events"
	>
		<HeartIcon class="size-4 shrink-0" />
		<span class="truncate font-medium tabular-nums">
			{{ formatCompactNumber(followers) }}
		</span>
	</div>
</template>
<style scoped>
.trim-text-box {
	text-box-trim: trim-both;
}
</style>
