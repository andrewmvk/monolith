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
						<span class="shrink-0 font-mono tabular-nums">{{ versionChange }}</span>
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
				<div v-if="groups.length > 0" class="@container flex flex-col gap-4 px-6">
					<ChangeGroupCard
						v-for="group in groups"
						:key="group.id"
						v-model="choices"
						:group="group"
						:theirs-label="formatMessage(messages.useModpacks)"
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

import type { ModpackChoices } from '@/platform/app-lib/modpack-history/types'
import ChangeGroupCard from '@/shared/components/change-groups/change-group.vue'

import { buildPreviewGroups } from './change-rows'
import type { ModpackReview, ModpackReviewRequest } from './context'
import { describeWarning } from './review-warnings'
import { useAutomaticInstanceUpdates } from './use-automatic-instance-updates'

const { formatMessage } = useVIntl()
const automaticInstances = useAutomaticInstanceUpdates()

const modal = ref<InstanceType<typeof ContentDiffModal>>()
const request = ref<ModpackReviewRequest>()
const choices = ref<ModpackChoices>({})
const noDiffs: ContentDiffItem[] = []

const messages = defineMessages({
	intro: {
		id: 'modpack-history.review.intro-choose',
		defaultMessage: "Your changes stay unless you choose the modpack's version of them.",
	},
	useModpacks: {
		id: 'modpack-history.review.use-modpacks',
		defaultMessage: "Use the modpack's",
	},
	nothingToShow: {
		id: 'modpack-history.review.nothing-to-show',
		defaultMessage: 'This update does not touch anything you changed.',
	},
})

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
	const from = preview.from.label
	const to = preview.to.label
	if (from && to) return `${from} → ${to}`
	return to ?? from
})

function open(next: ModpackReviewRequest) {
	request.value = next
	choices.value = Object.fromEntries(
		next.preview.conflicts.map((conflict) => [conflict.id, 'mine'] as const),
	)
	modal.value?.show()
}

function confirmUpdate() {
	const current = request.value
	if (current) void current.confirm(choices.value).catch(() => undefined)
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
