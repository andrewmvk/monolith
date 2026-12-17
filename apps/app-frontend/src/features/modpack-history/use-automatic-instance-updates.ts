import { useQueryClient } from '@tanstack/vue-query'

import { get_by_instance_id } from '@/helpers/process'
import { instanceListQueryOptions } from '@/pages/instance/query-options'
import { checkModpackUpdate, getModpackHistory } from '@/platform/app-lib/modpack-history/commands'
import type { ModpackOwner, ModpackUpdateSource } from '@/platform/app-lib/modpack-history/types'

import { useInstanceModpackUpdate } from './use-instance-modpack-update'

interface CandidateInstance {
	id: string
	name: string
	install_stage: string
	quarantined: boolean
	link?: { type: string } | null
}

function isCandidate(instance: CandidateInstance) {
	return (
		(instance.link?.type === 'modrinth_modpack' || instance.link?.type === 'imported_modpack') &&
		instance.install_stage === 'installed' &&
		!instance.quarantined
	)
}

export function useAutomaticInstanceUpdates() {
	const queryClient = useQueryClient()
	const { applyUpdate, announceNeedsReview } = useInstanceModpackUpdate()

	async function checkInstance(instance: CandidateInstance) {
		const owner: ModpackOwner = { kind: 'instance', id: instance.id }
		const history = await getModpackHistory(owner)
		if (history.current?.summary.update_mode !== 'automatic') return
		const processes = await get_by_instance_id(instance.id)
		if (Array.isArray(processes) && processes.length > 0) return
		const check = await checkModpackUpdate(owner)
		if (!check.available) return
		if (check.source === 'file') return
		const source: ModpackUpdateSource = {
			type: check.source,
			project_id: check.available.project_id,
			version_id: check.available.version_id,
		}
		const target = { id: instance.id, name: instance.name }
		const outcome = await applyUpdate(target, source, {}, 'automatic')
		if (outcome?.outcome === 'needs_review') {
			announceNeedsReview(target, source, check.available.version_id, outcome.conflicts)
		}
	}

	async function checkAll() {
		const instances = await queryClient.fetchQuery(instanceListQueryOptions())
		for (const instance of instances.filter(isCandidate)) {
			await checkInstance(instance).catch(() => undefined)
		}
		return instances.length
	}

	return { checkAll }
}
