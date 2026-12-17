import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'

import { install_job_get, wait_for_install_job } from '@/helpers/install'
import {
	applyInstanceModpackUpdate,
	previewModpackUpdate,
} from '@/platform/app-lib/modpack-history/commands'
import type {
	InstanceUpdateOutcome,
	ModpackChoices,
	ModpackOwner,
	ModpackUpdateSource,
	ModpackUpdateTrigger,
} from '@/platform/app-lib/modpack-history/types'
import { injectAppEvents } from '@/providers/app-events'

import { useModpackHistoryFailureNotifier } from './error-messages'
import { invalidateModpackOwner } from './queries'
import { type ReviewResult, useModpackUpdateReview } from './use-modpack-update-review'

interface ModpackInstance {
	id: string
	name: string
}

const messages = defineMessages({
	updatedTitle: {
		id: 'modpack-history.instance.updated-title',
		defaultMessage: 'Modpack updated',
	},
	updatedText: {
		id: 'modpack-history.instance.updated-text',
		defaultMessage: '{name} is up to date, and your changes were kept.',
	},
	updateFailed: {
		id: 'modpack-history.instance.update-failed',
		defaultMessage: 'Failed to update the modpack',
	},
	needsReviewTitle: {
		id: 'modpack-history.instance.needs-review-title',
		defaultMessage: 'An update needs your review',
	},
	needsReviewText: {
		id: 'modpack-history.instance.needs-review-text',
		defaultMessage:
			'{name} has an update, and {count, plural, one {# of your changes clashes} other {# of your changes clash}} with it. Nothing was changed.',
	},
	review: { id: 'modpack-history.instance.review', defaultMessage: 'Review changes' },
})

const notifiedReviews = new Set<string>()

function instanceOwner(instanceId: string): ModpackOwner {
	return { kind: 'instance', id: instanceId }
}

export function useInstanceModpackUpdate() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()
	const appEvents = injectAppEvents()
	const notifyFailure = useModpackHistoryFailureNotifier()
	const { reviewBeforeUpdate: reviewUpdate } = useModpackUpdateReview()

	function refresh(instanceId: string) {
		invalidateModpackOwner(queryClient, { kind: 'instance', id: instanceId })
	}

	async function announceWhenDone(instance: ModpackInstance, jobId: string) {
		try {
			await wait_for_install_job(appEvents, jobId)
			addNotification({
				type: 'success',
				title: formatMessage(messages.updatedTitle),
				text: formatMessage(messages.updatedText, { name: instance.name }),
			})
		} catch (error) {
			const job = await install_job_get(jobId).catch(() => null)
			if (job?.status !== 'canceled') {
				notifyFailure(formatMessage(messages.updateFailed), error)
			}
		}
	}

	async function applyUpdate(
		instance: ModpackInstance,
		source: ModpackUpdateSource,
		choices: ModpackChoices,
		trigger: ModpackUpdateTrigger,
	): Promise<InstanceUpdateOutcome | undefined> {
		let outcome: InstanceUpdateOutcome
		try {
			outcome = await applyInstanceModpackUpdate(instance.id, { source, choices, trigger })
		} catch (error) {
			notifyFailure(formatMessage(messages.updateFailed), error)
			return undefined
		} finally {
			refresh(instance.id)
		}
		if (outcome.outcome === 'started') {
			await announceWhenDone(instance, outcome.job.job_id)
			refresh(instance.id)
		}
		return outcome
	}

	async function reviewBeforeUpdate(
		instance: ModpackInstance,
		source: ModpackUpdateSource,
	): Promise<ReviewResult> {
		return await reviewUpdate({
			packName: instance.name,
			preview: () =>
				previewModpackUpdate(
					instanceOwner(instance.id),
					source,
					crypto.randomUUID(),
					() => undefined,
				),
			apply: async (choices) => {
				await applyUpdate(instance, source, choices, 'manual')
			},
		})
	}

	function announceNeedsReview(
		instance: ModpackInstance,
		source: ModpackUpdateSource,
		versionKey: string,
		conflicts: number,
	) {
		const key = `${instance.id}:${versionKey}`
		if (notifiedReviews.has(key)) return
		notifiedReviews.add(key)
		addNotification({
			type: 'info',
			title: formatMessage(messages.needsReviewTitle),
			text: formatMessage(messages.needsReviewText, { name: instance.name, count: conflicts }),
			buttons: [
				{
					label: formatMessage(messages.review),
					action: async () => {
						const result = await reviewBeforeUpdate(instance, source)
						if (result === 'proceed') await applyUpdate(instance, source, {}, 'manual')
					},
				},
			],
		})
	}

	return { reviewBeforeUpdate, applyUpdate, announceNeedsReview }
}
