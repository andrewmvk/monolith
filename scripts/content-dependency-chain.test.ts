import assert from 'node:assert/strict'
import { test } from 'node:test'

import {
	type DependencyNode,
	resolveDependencyChain,
	resolveSideChain,
	type SideDependencyNode,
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

function sideNode(
	id: string,
	requires: string[] = [],
	sides = { server: true, player: true },
	rest: Partial<SideDependencyNode> = {},
) {
	return { id, enabled: true, requires, sides, ...rest } satisfies SideDependencyNode
}

test('turning a side off for a library turns it off for everything that needs it there', () => {
	const nodes = [sideNode('lib'), sideNode('a', ['lib']), sideNode('b', ['a']), sideNode('free')]
	const chain = resolveSideChain(nodes, ['lib'], 'server')
	assert.deepEqual(chain.dependents.sort(), ['a', 'b'])
	assert.deepEqual(chain.orphans, [])
})

test('content that does not run on the side is not part of a side chain', () => {
	const nodes = [
		sideNode('lib'),
		sideNode('onlyPlayer', ['lib'], { server: false, player: true }),
		sideNode('off', ['lib'], { server: true, player: true }, { enabled: false }),
		sideNode('both', ['lib']),
	]
	assert.deepEqual(resolveSideChain(nodes, ['lib'], 'server').dependents, ['both'])
	assert.deepEqual(resolveSideChain(nodes, ['lib'], 'player').dependents.sort(), [
		'both',
		'onlyPlayer',
	])
})

test('the library is offered on the side its last dependent leaves', () => {
	const nodes = [
		sideNode('lib'),
		sideNode('a', ['lib'], { server: false, player: true }),
		sideNode('b', ['lib']),
	]
	const last = resolveSideChain(nodes, ['b'], 'server')
	assert.deepEqual(last.dependents, [])
	assert.deepEqual(last.orphans, ['lib'])
	const notLast = resolveSideChain(
		[sideNode('lib'), sideNode('a', ['lib']), sideNode('b', ['lib'])],
		['b'],
		'server',
	)
	assert.deepEqual(notLast.orphans, [])
})

test('a library that other content keeps on the side is not offered, even if it left another one', () => {
	const nodes = [
		sideNode('lib'),
		sideNode('a', ['lib'], { server: true, player: false }),
		sideNode('b', ['lib'], { server: false, player: true }),
	]
	assert.deepEqual(resolveSideChain(nodes, ['a'], 'server').orphans, ['lib'])
	assert.deepEqual(resolveSideChain(nodes, ['a'], 'player').orphans, [])
})

test('content that cannot leave the side stays and keeps its library there', () => {
	const nodes = [
		sideNode('lib'),
		sideNode('locked', ['lib'], { server: true, player: true }, { changeable: false }),
		sideNode('a', ['lib']),
	]
	const chain = resolveSideChain(nodes, ['lib'], 'server')
	assert.deepEqual(chain.dependents, ['a'])
	assert.deepEqual(resolveSideChain(nodes, ['a'], 'server').orphans, [])
})
