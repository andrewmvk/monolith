import type { ConfigChoices, ConfigPlan } from '@/platform/app-lib/server-invites/types'

export type ConfigChoice = 'mine' | 'owner'

export interface ConfigApplyRequest {
	bundle: string
	choices: ConfigChoices
}

export function defaultConfigChoices(plan: ConfigPlan | null | undefined) {
	const choices: Record<string, ConfigChoice> = {}
	for (const change of plan?.changes ?? []) {
		if (change.conflict) choices[change.path] = 'mine'
	}
	return choices
}

export function replacedCount(
	plan: ConfigPlan | null | undefined,
	picked: Record<string, ConfigChoice>,
) {
	return (plan?.changes ?? []).filter(
		(change) => change.conflict && picked[change.path] === 'owner',
	).length
}

export function configRequest(
	plan: ConfigPlan,
	picked: Record<string, ConfigChoice>,
): ConfigApplyRequest {
	const conflicts = plan.changes.filter((change) => change.conflict)
	return {
		bundle: plan.bundle,
		choices: {
			use_owner: conflicts.filter((c) => picked[c.path] === 'owner').map((c) => c.path),
			keep_mine: conflicts.filter((c) => picked[c.path] !== 'owner').map((c) => c.path),
		},
	}
}

export function automaticConfigRequest(
	plan: ConfigPlan | null | undefined,
): ConfigApplyRequest | undefined {
	return plan ? { bundle: plan.bundle, choices: { use_owner: [], keep_mine: [] } } : undefined
}
