import assert from 'node:assert/strict'
import { test } from 'node:test'

import {
	type DependencyNode,
	resolveDependencyChain,
} from '../packages/ui/src/layouts/shared/content-tab/utils/dependency-chain.ts'

function node(id: string, requires: string[] = [], rest: Partial<DependencyNode> = {}) {
	return { id, enabled: true, requires, ...rest } satisfies DependencyNode
}

test('switching off a library switches off everything that needs it, through the chain', () => {
	const nodes = [node('lib'), node('a', ['lib']), node('b', ['a']), node('free')]
	const chain = resolveDependencyChain(nodes, ['lib'], 'disable')
	assert.deepEqual(chain.dependents.sort(), ['a', 'b'])
	assert.deepEqual(chain.orphans, [])
})

test('content that is already off is not part of a disable chain, but is of a removal', () => {
	const nodes = [node('lib'), node('a', ['lib'], { enabled: false })]
	assert.deepEqual(resolveDependencyChain(nodes, ['lib'], 'disable').dependents, [])
	assert.deepEqual(resolveDependencyChain(nodes, ['lib'], 'remove').dependents, ['a'])
})

test('a library goes off with the last thing that needed it', () => {
	const nodes = [node('lib'), node('a', ['lib']), node('b', ['lib'])]
	assert.deepEqual(resolveDependencyChain(nodes, ['a'], 'disable').orphans, [])
	const both = resolveDependencyChain(
		[node('lib'), node('a', ['lib']), node('b', ['lib'], { enabled: false })],
		['a'],
		'disable',
	)
	assert.deepEqual(both.orphans, ['lib'])
})

test('a library nothing needed before is left alone', () => {
	const nodes = [node('lib'), node('a')]
	assert.deepEqual(resolveDependencyChain(nodes, ['a'], 'disable'), { dependents: [], orphans: [] })
})

test('orphans can orphan their own libraries', () => {
	const nodes = [node('base'), node('lib', ['base']), node('a', ['lib'])]
	assert.deepEqual(resolveDependencyChain(nodes, ['a'], 'disable').orphans, ['lib', 'base'])
})

test('content that cannot change never joins and keeps its library on', () => {
	const nodes = [
		node('lib'),
		node('locked', ['lib'], { changeable: false }),
		node('a', ['lib']),
	]
	const chain = resolveDependencyChain(nodes, ['lib'], 'disable')
	assert.deepEqual(chain.dependents, ['a'])
	const other = resolveDependencyChain(nodes, ['a'], 'disable')
	assert.deepEqual(other.orphans, [])
})

test('links between different groups are ignored', () => {
	const nodes = [
		node('lib', [], { group: 'server' }),
		node('clientMod', ['lib'], { group: 'client' }),
		node('serverMod', ['lib'], { group: 'server' }),
	]
	const chain = resolveDependencyChain(nodes, ['lib'], 'disable')
	assert.deepEqual(chain.dependents, ['serverMod'])
	assert.deepEqual(resolveDependencyChain(nodes, ['clientMod'], 'disable').orphans, [])
})

test('requirements that are not installed and cycles are harmless', () => {
	const nodes = [node('a', ['b', 'missing', 'a']), node('b', ['a'])]
	const chain = resolveDependencyChain(nodes, ['a'], 'disable')
	assert.deepEqual(chain.dependents, ['b'])
})
