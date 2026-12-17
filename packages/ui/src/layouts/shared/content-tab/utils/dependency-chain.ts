/** One installed piece of content as the dependency chain sees it. */
export interface DependencyNode {
	id: string
	enabled: boolean
	/** The ids of the installed content this one needs. */
	requires: readonly string[]
	/** Whether the user may switch it off or remove it. Content that cannot change never joins a chain. */
	changeable?: boolean
	/** Only a link between two nodes with the same value counts, when it is set on both. */
	group?: string
}

export interface DependencyChain {
	/** Content that needs what is changing, so it has to change too. */
	dependents: string[]
	/** Content that only what is changing needed, so it is switched off. */
	orphans: string[]
}

export type DependencyAction = 'disable' | 'remove'

/**
 * What else has to change when `changing` is switched off or removed.
 *
 * - Content that needs something that is changing changes with it. Switching off only reaches
 *   content that is on, removing reaches all of it, since a disabled file would still be missing
 *   its requirement.
 * - Content that is still on, is needed by something that is changing and by nothing else that is
 *   on, has no use left and is switched off.
 *
 * Both rules repeat until nothing is added. A node that is not `changeable` is left alone and does
 * not count as a reason to keep something on, and a link between nodes of different `group`s is
 * ignored.
 */
export function resolveDependencyChain(
	nodes: readonly DependencyNode[],
	changing: readonly string[],
	action: DependencyAction,
): DependencyChain {
	const byId = new Map(nodes.map((node) => [node.id, node]))
	const linked = (from: DependencyNode, to: DependencyNode) =>
		from.group === undefined || to.group === undefined || from.group === to.group

	const requiredBy = new Map<string, DependencyNode[]>()
	for (const node of nodes) {
		for (const requirement of new Set(node.requires)) {
			const target = byId.get(requirement)
			if (!target || target.id === node.id || !linked(node, target)) continue
			const list = requiredBy.get(target.id)
			if (list) list.push(node)
			else requiredBy.set(target.id, [node])
		}
	}

	const inChain = new Set(changing.filter((id) => byId.has(id)))
	const dependents: string[] = []
	const orphans: string[] = []
	const canChange = (node: DependencyNode) => node.changeable !== false

	let grew = true
	while (grew) {
		grew = false
		for (const id of [...inChain]) {
			for (const dependent of requiredBy.get(id) ?? []) {
				if (inChain.has(dependent.id) || !canChange(dependent)) continue
				if (action === 'disable' && !dependent.enabled) continue
				inChain.add(dependent.id)
				dependents.push(dependent.id)
				grew = true
			}
		}
		for (const node of nodes) {
			if (inChain.has(node.id) || !node.enabled || !canChange(node)) continue
			const users = requiredBy.get(node.id) ?? []
			const losesAUser = users.some((user) => inChain.has(user.id))
			const stillUsed = users.some((user) => !inChain.has(user.id) && user.enabled)
			if (!losesAUser || stillUsed) continue
			inChain.add(node.id)
			orphans.push(node.id)
			grew = true
		}
	}

	return { dependents, orphans }
}

/** A side content can be enabled for. */
export type DependencySide = 'server' | 'player'

/** One installed piece of content as the dependency chain sees it when only a side changes. */
export interface SideDependencyNode extends Omit<DependencyNode, 'enabled'> {
	/** Whether the content is on at all. Content that is off runs on no side. */
	enabled: boolean
	/** The sides the content is enabled for. */
	sides: Readonly<Record<DependencySide, boolean>>
}

/**
 * What else is affected when `changing` is no longer enabled for `side`, the same way as when it is
 * switched off, but only counting content that runs on that side.
 *
 * - `dependents` need what is changing and run on the side, so they have to leave it too.
 * - `orphans` are only there for what is changing, or for its dependents, on that side. They can
 *   leave it too, since nothing that still runs there needs them any more.
 *
 * Set `changeable` to `false` on content that cannot leave the side.
 */
export function resolveSideChain(
	nodes: readonly SideDependencyNode[],
	changing: readonly string[],
	side: DependencySide,
): DependencyChain {
	return resolveDependencyChain(
		nodes.map(({ sides, enabled, ...node }) => ({ ...node, enabled: enabled && sides[side] })),
		changing,
		'disable',
	)
}
