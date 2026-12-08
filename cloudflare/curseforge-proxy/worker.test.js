import assert from 'node:assert/strict'
import { beforeEach, describe, it } from 'node:test'

import worker from './worker.js'

const BASE = 'https://curseforge.example.workers.dev'
const SECRET = 'SECRET-KEY-0123456789'

let upstreamCalls
let upstreamReply
let cacheStore

function reply(status, body = '{"data":{}}', headers = {}) {
	return () => new Response(body, { status, headers })
}

beforeEach(() => {
	upstreamCalls = []
	upstreamReply = reply(200)
	cacheStore = new Map()
	globalThis.fetch = async (url, init) => {
		upstreamCalls.push({ url: String(url), init })
		return upstreamReply()
	}
	globalThis.caches = {
		default: {
			async match(request) {
				const stored = cacheStore.get(request.url)
				return stored ? new Response(stored.slice(0)) : undefined
			},
			async put(request, response) {
				cacheStore.set(request.url, await response.arrayBuffer())
			},
		},
	}
})

function createLimiter(allow = true) {
	const calls = []
	return {
		calls,
		allow,
		async limit({ key }) {
			calls.push(key)
			return { success: this.allow }
		},
	}
}

function createEnv(overrides = {}) {
	return {
		CURSEFORGE_API_KEY: SECRET,
		RATE_IP: createLimiter(),
		RATE_ALL: createLimiter(),
		...overrides,
	}
}

function createContext() {
	const pending = []
	return { pending, waitUntil: (promise) => pending.push(promise) }
}

async function call(path, { method = 'GET', body, env = createEnv(), headers = {} } = {}) {
	const ctx = createContext()
	const request = new Request(`${BASE}${path}`, {
		method,
		headers: { 'content-type': 'application/json', ...headers },
		body: body === undefined ? undefined : typeof body === 'string' ? body : JSON.stringify(body),
	})
	const response = await worker.fetch(request, env, ctx)
	await Promise.all(ctx.pending)
	return response
}

describe('routes', () => {
	it('answers nothing outside the allowed routes', async () => {
		for (const [method, path] of [
			['GET', '/'],
			['GET', '/v1/games'],
			['GET', '/v1/mods/abc'],
			['GET', '/v1/mods/1/files/2'],
			['GET', '/v1/mods/1/changelog'],
			['POST', '/v1/mods/search'],
			['POST', '/v1/mods/1'],
			['GET', '/v1/fingerprints/432'],
			['POST', '/v1/fingerprints/1'],
			['DELETE', '/v1/mods/1'],
		]) {
			const response = await call(path, { method })
			assert.equal(response.status, 404, `${method} ${path}`)
		}
		assert.equal(upstreamCalls.length, 0)
	})

	it('adds the key upstream and never gives it back', async () => {
		upstreamReply = reply(200, '{"data":{"id":7}}', { 'x-api-key': SECRET, 'set-cookie': 'a=b' })
		const response = await call('/v1/mods/7')
		assert.equal(response.status, 200)
		assert.equal(upstreamCalls.length, 1)
		assert.equal(upstreamCalls[0].url, 'https://api.curseforge.com/v1/mods/7')
		assert.equal(upstreamCalls[0].init.headers['x-api-key'], SECRET)
		assert.deepEqual(await response.json(), { data: { id: 7 } })
		assert.equal(response.headers.get('x-api-key'), null)
		assert.equal(response.headers.get('set-cookie'), null)
		assert.equal(response.headers.get('cache-control'), 'no-store')
	})

	it('does not send the headers of the caller upstream', async () => {
		await call('/v1/mods/7', { headers: { 'x-api-key': 'theirs', authorization: 'Bearer x', cookie: 'a=b' } })
		const sent = upstreamCalls[0].init.headers
		assert.equal(sent['x-api-key'], SECRET)
		assert.equal(sent.authorization, undefined)
		assert.equal(sent.cookie, undefined)
	})

	it('refuses to work without the secret', async () => {
		const response = await call('/v1/mods/7', { env: createEnv({ CURSEFORGE_API_KEY: undefined }) })
		assert.equal(response.status, 503)
		assert.equal(upstreamCalls.length, 0)
	})
})

describe('queries', () => {
	const search = 'gameId=432&classId=6&sortField=6&sortOrder=desc&index=0&pageSize=20'

	it('passes a search on with its parameters in a fixed order', async () => {
		const response = await call(`/v1/mods/search?${search}&searchFilter=sodium%20extra&gameVersion=1.20.1`)
		assert.equal(response.status, 200)
		assert.equal(
			upstreamCalls[0].url,
			'https://api.curseforge.com/v1/mods/search?classId=6&gameId=432&gameVersion=1.20.1&index=0&pageSize=20&searchFilter=sodium%20extra&sortField=6&sortOrder=desc',
		)
	})

	it('refuses what the client never sends', async () => {
		for (const query of [
			'classId=6',
			'gameId=1&classId=6',
			`${search}&extra=1`,
			`${search}&pageSize=20`,
			'gameId=432&pageSize=51',
			'gameId=432&pageSize=0',
			'gameId=432&index=9990&pageSize=50',
			'gameId=432&sortOrder=sideways',
			'gameId=432&classId=six',
			'gameId=432&categoryIds=%5B1%2C%22x%22%5D',
			`gameId=432&searchFilter=${'a'.repeat(101)}`,
			'gameId=432&gameVersion=1.20.1%0Ax',
		]) {
			const response = await call(`/v1/mods/search?${query}`)
			assert.equal(response.status, 400, query)
		}
		assert.equal((await call('/v1/mods/7?gameId=432')).status, 400)
		assert.equal((await call('/v1/categories')).status, 400)
		assert.equal(upstreamCalls.length, 0)
	})

	it('takes lists in the form the client writes them', async () => {
		const response = await call(
			'/v1/mods/search?gameId=432&categoryIds=%5B406%2C407%5D&gameVersions=%5B%221.20.1%22%2C%221.20.2%22%5D&modLoaderTypes=%5B1%2C4%5D',
		)
		assert.equal(response.status, 200)
	})

	it('passes file pages and categories on', async () => {
		assert.equal((await call('/v1/mods/9/files?index=50&pageSize=50&gameVersion=1.20.1')).status, 200)
		assert.equal((await call('/v1/categories?gameId=432&classId=6')).status, 200)
		assert.equal((await call('/v1/mods/9/files/5/download-url')).status, 200)
		assert.equal((await call('/v1/mods/9/description')).status, 200)
		assert.equal(upstreamCalls.length, 4)
	})
})

describe('bodies', () => {
	it('sends a clean copy of the body upstream', async () => {
		const response = await call('/v1/mods', {
			method: 'POST',
			body: { modIds: [3, 1, 3], filterPcOnly: false, sneaky: 'x' },
		})
		assert.equal(response.status, 200)
		assert.equal(upstreamCalls[0].url, 'https://api.curseforge.com/v1/mods')
		assert.equal(upstreamCalls[0].init.body, '{"modIds":[1,3],"filterPcOnly":false}')
		assert.equal(upstreamCalls[0].init.headers['content-type'], 'application/json')
	})

	it('takes files and fingerprints', async () => {
		assert.equal((await call('/v1/mods/files', { method: 'POST', body: { fileIds: [5] } })).status, 200)
		assert.equal(
			(await call('/v1/fingerprints/432', { method: 'POST', body: { fingerprints: [0, 12345] } })).status,
			200,
		)
		assert.equal(upstreamCalls[1].init.body, '{"fingerprints":[0,12345]}')
	})

	it('refuses bodies of the wrong shape or size', async () => {
		const wrong = [
			['/v1/mods', {}],
			['/v1/mods', { modIds: [] }],
			['/v1/mods', { modIds: ['1'] }],
			['/v1/mods', { modIds: [-1] }],
			['/v1/mods', { modIds: [4294967296] }],
			['/v1/mods', { modIds: [1], filterPcOnly: 'yes' }],
			['/v1/mods', { modIds: Array.from({ length: 1001 }, (_, index) => index) }],
			['/v1/mods/files', { fileIds: 5 }],
			['/v1/fingerprints/432', { fingerprints: Array.from({ length: 2001 }, (_, index) => index) }],
			['/v1/mods', 'not json'],
			['/v1/mods', '[1,2]'],
			['/v1/mods?extra=1', { modIds: [1] }],
		]
		for (const [path, body] of wrong) {
			const response = await call(path, { method: 'POST', body })
			assert.equal(response.status, 400, `${path} ${JSON.stringify(body).slice(0, 40)}`)
		}
		const large = await call('/v1/mods', { method: 'POST', body: `{"modIds":[1],"pad":"${'x'.repeat(70000)}"}` })
		assert.equal(large.status, 413)
		assert.equal(upstreamCalls.length, 0)
	})
})

describe('answers', () => {
	it('passes missing and invalid requests on', async () => {
		upstreamReply = reply(404, '{"error":"x"}')
		assert.equal((await call('/v1/mods/7')).status, 404)
		upstreamReply = reply(400, '{"error":"x"}')
		assert.equal((await call('/v1/mods/8')).status, 400)
	})

	it('keeps a refused key apart from a file the author blocks', async () => {
		upstreamReply = reply(403, '{"error":"forbidden"}')
		assert.equal((await call('/v1/mods/7')).status, 502)
		assert.equal((await call('/v1/mods/7/files/5/download-url')).status, 403)
		upstreamReply = reply(401, '{"error":"unauthorized"}')
		assert.equal((await call('/v1/mods/7/files/5/download-url')).status, 502)
	})

	it('passes the wait of a limited key on', async () => {
		upstreamReply = reply(429, '{}', { 'retry-after': '7' })
		const response = await call('/v1/mods/7')
		assert.equal(response.status, 429)
		assert.equal(response.headers.get('retry-after'), '7')
		upstreamReply = reply(429, '{}')
		assert.equal((await call('/v1/mods/8')).headers.get('retry-after'), '5')
	})

	it('turns upstream failures and a network error into 502', async () => {
		upstreamReply = reply(500, 'boom')
		assert.equal((await call('/v1/mods/7')).status, 502)
		globalThis.fetch = async () => {
			throw new Error(`connect failed with ${SECRET}`)
		}
		const response = await call('/v1/mods/9')
		assert.equal(response.status, 502)
		assert.ok(!(await response.text()).includes(SECRET))
	})

	it('refuses an answer that is too large', async () => {
		upstreamReply = reply(200, '{}', { 'content-length': String(9 * 1024 * 1024) })
		assert.equal((await call('/v1/mods/7')).status, 502)
	})
})

describe('limits and cache', () => {
	it('stops a caller that is over the limit before it reaches the API', async () => {
		const env = createEnv({ RATE_IP: createLimiter(false) })
		const response = await call('/v1/mods/7', { env, headers: { 'cf-connecting-ip': '203.0.113.9' } })
		assert.equal(response.status, 429)
		assert.ok(Number(response.headers.get('retry-after')) >= 1)
		assert.deepEqual(env.RATE_IP.calls, ['203.0.113.9'])
		assert.equal(upstreamCalls.length, 0)
	})

	it('stops everyone when the total limit is used up', async () => {
		const env = createEnv({ RATE_ALL: createLimiter(false) })
		assert.equal((await call('/v1/mods/7', { env })).status, 429)
		assert.equal(upstreamCalls.length, 0)
	})

	it('answers a repeated read from the cache', async () => {
		upstreamReply = reply(200, '{"data":{"id":7}}')
		await call('/v1/mods/7')
		const again = await call('/v1/mods/7')
		assert.equal(again.status, 200)
		assert.deepEqual(await again.json(), { data: { id: 7 } })
		assert.equal(upstreamCalls.length, 1)
	})

	it('answers a repeated batch from the cache, whatever the order of the ids', async () => {
		await call('/v1/mods', { method: 'POST', body: { modIds: [2, 1] } })
		await call('/v1/mods', { method: 'POST', body: { modIds: [1, 2] } })
		assert.equal(upstreamCalls.length, 1)
		await call('/v1/mods', { method: 'POST', body: { modIds: [1, 3] } })
		assert.equal(upstreamCalls.length, 2)
	})

	it('does not keep failures', async () => {
		upstreamReply = reply(404, '{}')
		await call('/v1/mods/7')
		await call('/v1/mods/7')
		assert.equal(upstreamCalls.length, 2)
	})

	it('works where there is no cache', async () => {
		globalThis.caches = undefined
		assert.equal((await call('/v1/mods/7')).status, 200)
	})
})
