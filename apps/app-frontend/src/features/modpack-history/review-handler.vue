<template>
	<ContentDiffModal
		ref="modal"
		:header="formatMessage(commonMessages.updateButton)"
		:diffs="noDiffs"
		:confirm-label="formatMessage(commonMessages.updateButton)"
		:confirm-icon="DownloadIcon"
		hide-diffs
		wide
		@confirm="confirmUpdate"
	>
		<template #intro>
			<div class="flex flex-col gap-3 px-6 pt-4">
				<div class="flex min-w-0 items-center gap-2 text-sm text-secondary">
					<PackageIcon class="size-4 shrink-0" aria-hidden="true" />
					<span class="min-w-0 truncate font-semibold text-contrast">{{ packName }}</span>
					<template v-if="versionChange">
						<BulletDivider />
						<span class="shrink-0">{{ versionChange }}</span>
					</template>
				</div>
				<p class="m-0 text-sm text-secondary">{{ formatMessage(messages.intro) }}</p>
			</div>
		</template>
		<template #extra>
			<div class="flex flex-col gap-4 pt-4">
				<div v-if="warnings.length > 0" class="flex flex-col gap-2 px-6">
					<Admonition
						v-for="warning in warnings"
						:key="warning.key"
						:type="warning.type"
						:body="warning.text"
					/>
				</div>
				<div v-if="groups.length > 0" class="@container flex flex-col gap-3 px-6">
					<ChangeGroupCard
						v-for="group in groups"
						:key="group.id"
						v-model="choices"
						:group="group"
						:theirs-label="formatMessage(messages.useDevs)"
					/>
				</div>
				<p v-else class="m-0 px-6 text-secondary">{{ formatMessage(messages.nothingToShow) }}</p>
			</div>
		</template>
	</ContentDiffModal>
</template>

<script setup lang="ts">
import { DownloadIcon, PackageIcon } from '@modrinth/assets'
import {
	Admonition,
	BulletDivider,
	commonMessages,
	type ContentDiffItem,
	ContentDiffModal,
	defineMessages,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, ref } from 'vue'

import ChangeGroupCard from '@/features/server-invites/change-group.vue'
import type { ConfigChoice } from '@/features/server-invites/config-apply'
import type { ModpackChoices, ModpackVersionInfo } from '@/platform/app-lib/modpack-history/types'

import { buildPreviewGroups } from './change-rows'
import type { ModpackReview, ModpackReviewRequest } from './context'
import { describeWarning } from './review-warnings'
import { useAutomaticInstanceUpdates } from './use-automatic-instance-updates'

const { formatMessage } = useVIntl()
const automaticInstances = useAutomaticInstanceUpdates()

const modal = ref<InstanceType<typeof ContentDiffModal>>()
const request = ref<ModpackReviewRequest>()
const choices = ref<Record<string, ConfigChoice>>({})
const noDiffs: ContentDiffItem[] = []

const messages = defineMessages({
	intro: {
		id: 'modpack-history.review.intro',
		defaultMessage:
			"Your changes stay unless you choose the dev's version of something that you and the dev both changed.",
	},
	useDevs: { id: 'modpack-history.review.use-devs', defaultMessage: "Use the dev's" },
	nothingToShow: {
		id: 'modpack-history.review.nothing-to-show',
		defaultMessage: 'This update does not touch anything you changed.',
	},
})

function versionName(version: ModpackVersionInfo) {
	if (version.label) return version.label
	return version.version_key.length <= 16 ? version.version_key : null
}

const packName = computed(() => request.value?.packName ?? '')
const groups = computed(() =>
	request.value ? buildPreviewGroups(request.value.preview, formatMessage) : [],
)
const warnings = computed(
	() =>
		request.value?.preview.warnings.map((warning) => describeWarning(warning, formatMessage)) ?? [],
)
const versionChange = computed(() => {
	const preview = request.value?.preview
	if (!preview) return null
	const from = versionName(preview.from)
	const to = versionName(preview.to)
	if (from && to) return `${from} → ${to}`
	return to ?? from
})

function toChoices(): ModpackChoices {
	const picked: ModpackChoices = {}
	for (const [id, choice] of Object.entries(choices.value)) {
		picked[id] = choice === 'owner' ? 'theirs' : 'mine'
	}
	return picked
}

function open(next: ModpackReviewRequest) {
	request.value = next
	choices.value = Object.fromEntries(
		next.preview.conflicts.map((conflict) => [conflict.id, 'mine'] as const),
	)
	modal.value?.show()
}

function confirmUpdate() {
	const current = request.value
	if (current) void current.confirm(toChoices()).catch(() => undefined)
}

const review: ModpackReview = { open }

defineExpose({ review })

useQuery({
	queryKey: ['modpack-automatic-updates'],
	queryFn: automaticInstances.checkAll,
	refetchInterval: 60 * 60 * 1000,
	refetchOnWindowFocus: false,
	staleTime: 60 * 60 * 1000,
	retry: false,
})
</script>
