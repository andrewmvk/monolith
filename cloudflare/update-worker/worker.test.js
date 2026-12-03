import assert from 'node:assert/strict'
import { beforeEach, describe, it } from 'node:test'

import worker, { serviceId, toBase64Url } from './worker.js'

const BASE = 'https://updates.example.workers.dev'
const START = Date.UTC(2027, 0, 15, 1, 0, 0) / 1000
const TTL = 60 * 24 * 60 * 60
const encoder = new TextEncoder()

let clock = START
Date.now = () => clock * 1000

function createKv() {
	const store = new Map()
	const puts = []
	const deletes = []
	const copy = (value) => (typeof value === 'string' ? value : new Uint8Array(value).slice().buffer)
	const read = (key, typeOrOptions) => {
		const entry = store.get(key)
		const type = typeof typeOrOptions === 'string' ? typeOrOptions : (typeOrOptions?.type ?? 'text')
		if (!entry) return { value: null, metadata: null }
		let value = entry.value
		if (type === 'text' && typeof value !== 'string') value = new TextDecoder().decode(value)
		if (type === 'arrayBuffer' && typeof value === 'string') value = encoder.encode(value).buffer
		return { value: typeof value === 'string' ? value : copy(value), metadata: entry.metadata ?? null }
	}
	return {
		store,
		puts,
		deletes,
		async put(key, value, options = {}) {
			const stored = typeof value === 'string' ? value : copy(value)
			store.set(key, { value: stored, metadata: options.metadata })
			puts.push({ key, value: stored, ...options })
		},
		async get(key, typeOrOptions) {
			return read(key, typeOrOptions).value
		},
		async getWithMetadata(key, typeOrOptions) {
			return read(key, typeOrOptions)
		},
		async delete(key) {
			store.delete(key)
			deletes.push(key)
		},
		expire(key) {
			store.delete(key)
		},
	}
}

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

async function createIdentity() {
	const pair = await crypto.subtle.generateKey({ name: 'Ed25519' }, true, ['sign', 'verify'])
	const publicKey = new Uint8Array(await crypto.subtle.exportKey('raw', pair.publicKey))
	return {
		privateKey: pair.privateKey,
		keyText: toBase64Url(publicKey),
		id: await serviceId(publicKey),
		async sign(message) {
			const signature = await crypto.subtle.sign({ name: 'Ed25519' }, pair.privateKey, encoder.encode(message))
			return toBase64Url(new Uint8Array(signature))
		},
	}
}

async function hashHex(bytes) {
	const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
	return Array.from(digest, (byte) => byte.toString(16).padStart(2, '0')).join('')
}

async function signedRequest(identity, method, what, options = {}) {
	const document = options.body ?? new Uint8Array(0)
	const bundle = options.bundle ?? new Uint8Array(0)
	const body = new Uint8Array(document.byteLength + bundle.byteLength)
	body.set(document)
	body.set(bundle, document.byteLength)
	const id = options.id ?? identity.id
	const path = `/v1/${id}/${what}`
	const timestamp = String(options.timestamp ?? clock)
	const signedBody = options.signedBody ?? body
	const signature =
		options.signature ??
		(await identity.sign(
			`monolith-update-v1
${method}
${path}
${timestamp}
${await hashHex(signedBody)}`,
		))
	const headers = {
		'x-monolith-key': options.keyText ?? identity.keyText,
		'x-monolith-timestamp': timestamp,
		'x-monolith-signature': signature,
		'cf-connecting-ip': options.ip ?? '203.0.113.7',
	}
	if (method === 'PUT' && !options.skipDocument) {
		headers['x-monolith-doc-signature'] =
			options.documentSignature ??
			(await identity.sign(`monolith-update-v1-doc
${id}
${await hashHex(document)}`))
	}
	if (bundle.byteLength > 0) headers['x-monolith-bundle'] = String(bundle.byteLength)
	return new Request(`${BASE}${path}`, {
		method,
		headers: { ...headers, ...(options.headers ?? {}) },
		body: method === 'PUT' ? (options.stream ?? body) : undefined,
		...(options.stream ? { duplex: 'half' } : {}),
	})
}

const UPDATE_BODY = encoder.encode('{"version":"1.0.0"}')
const BUNDLE_BODY = new Uint8Array([80, 75, 3, 4, 1, 2, 3, 4])

describe('update worker', () => {
	let env
	let owner

	beforeEach(async () => {
		clock = START
		env = { UPDATES: createKv(), RATE_WRITE: createLimiter(), RATE_READ: createLimiter() }
		owner = await createIdentity()
	})

	const send = (request) => worker.fetch(request, env)
	const publish = async (options = {}) =>
		send(await signedRequest(owner, 'PUT', 'update', { body: UPDATE_BODY, ...options }))

	it('registers the key on the first valid write (trust on first use)', async () => {
		const response = await publish()
		assert.equal(response.status, 204)
		const registration = env.UPDATES.store.get(`k:${owner.id}`)
		assert.equal(registration.value, owner.keyText)
		assert.deepEqual(registration.metadata, { t: START, w: START, d: '20270115', n: 1 })
		assert.ok(env.UPDATES.store.has(`u:${owner.id}`))
		assert.equal(env.UPDATES.store.get('reg:20270115').value, '1')
		assert.equal(env.UPDATES.store.get('bytes:20270115').value, String(UPDATE_BODY.byteLength))
	})

	it('rejects a key that does not hash to the id', async () => {
		const other = await createIdentity()
		const response = await send(
			await signedRequest(other, 'PUT', 'update', { body: UPDATE_BODY, id: owner.id }),
		)
		assert.equal(response.status, 403)
		assert.equal(env.UPDATES.puts.length, 0)
	})

	it('rejects a bad request signature', async () => {
		const response = await send(
			await signedRequest(owner, 'PUT', 'update', {
				body: UPDATE_BODY,
				signedBody: encoder.encode('something else'),
			}),
		)
		assert.equal(response.status, 401)
		assert.equal(env.UPDATES.puts.length, 0)
	})

	it('rejects a different key for an already registered id', async () => {
		const other = await createIdentity()
		await env.UPDATES.put(`k:${other.id}`, owner.keyText, {
			metadata: { t: 0, w: 0, d: '20270101', n: 1 },
		})
		const response = await send(await signedRequest(other, 'PUT', 'update', { body: UPDATE_BODY }))
		assert.equal(response.status, 403)
	})

	it('rejects malformed headers with 400', async () => {
		for (const headers of [
			{ 'x-monolith-key': 'short' },
			{ 'x-monolith-timestamp': '12ab' },
			{ 'x-monolith-signature': 'A'.repeat(86) + '=' },
			{ 'x-monolith-doc-signature': 'not-a-signature' },
		]) {
			const response = await publish({ headers })
			assert.equal(response.status, 400)
		}
		assert.equal(env.UPDATES.puts.length, 0)
	})

	it('enforces the five minute timestamp window', async () => {
		assert.equal((await publish({ timestamp: START - 301 })).status, 401)
		assert.equal((await publish({ timestamp: START + 301 })).status, 401)
		assert.equal((await publish({ timestamp: START - 300 })).status, 204)
	})

	it('rejects replayed and older timestamps', async () => {
		assert.equal((await publish()).status, 204)
		clock += 31
		assert.equal((await publish({ timestamp: START })).status, 409)
		assert.equal((await publish({ timestamp: START - 5 })).status, 409)
		assert.equal((await publish({ timestamp: START + 1 })).status, 204)
	})

	it('rejects oversized bodies by header and while streaming', async () => {
		const oversizedUpdate = 1024 * 1024 + 1
		const header = await publish({ headers: { 'content-length': String(oversizedUpdate) } })
		assert.equal(header.status, 413)
		const oversizedBundle = 4 * 1024 * 1024 + 1
		const bundleHeader = await publish({
			bundle: BUNDLE_BODY,
			headers: { 'content-length': String(oversizedBundle) },
		})
		assert.equal(bundleHeader.status, 413)

		let cancelled = false
		let sent = 0
		const stream = new ReadableStream({
			pull(controller) {
				sent += 512 * 1024
				controller.enqueue(new Uint8Array(512 * 1024))
			},
			cancel() {
				cancelled = true
			},
		})
		const streamed = await send(
			await signedRequest(owner, 'PUT', 'update', { stream, body: UPDATE_BODY }),
		)
		assert.equal(streamed.status, 413)
		assert.ok(cancelled)
		assert.ok(sent <= 2 * 1024 * 1024 + 512 * 1024)
		assert.equal(env.UPDATES.puts.length, 0)
	})

	it('accepts a bundle of exactly the maximum size and refuses a larger one', async () => {
		const largest = new Uint8Array(3 * 1024 * 1024).fill(7)
		assert.equal((await publish({ bundle: largest })).status, 204)
		clock += 31
		const larger = new Uint8Array(3 * 1024 * 1024 + 1).fill(7)
		assert.equal((await publish({ bundle: larger })).status, 400)
	})

	it('verifies the document signature and serves it on GET', async () => {
		const forged = await signedRequest(owner, 'PUT', 'update', {
			body: UPDATE_BODY,
			documentSignature: await owner.sign('monolith-update-v1-doc\nwrong'),
		})
		assert.equal((await send(forged)).status, 400)
		assert.equal(env.UPDATES.store.has(`u:${owner.id}`), false)

		assert.equal((await publish()).status, 204)
		const response = await send(new Request(`${BASE}/v1/${owner.id}/update`))
		assert.equal(response.status, 200)
		assert.deepEqual(new Uint8Array(await response.arrayBuffer()), UPDATE_BODY)
		const expected = await owner.sign(
			`monolith-update-v1-doc\n${owner.id}\n${await hashHex(UPDATE_BODY)}`,
		)
		assert.equal(response.headers.get('x-monolith-signature'), expected)
		assert.deepEqual(env.UPDATES.puts[0].metadata, { s: expected })
	})

	it('stores the bundle with the update, serves it, leaves it alone and deletes it', async () => {
		assert.equal((await publish({ bundle: BUNDLE_BODY })).status, 204)
		const get = await send(new Request(`${BASE}/v1/${owner.id}/bundle`))
		assert.equal(get.status, 200)
		assert.deepEqual(new Uint8Array(await get.arrayBuffer()), BUNDLE_BODY)
		const served = await send(new Request(`${BASE}/v1/${owner.id}/update`))
		assert.deepEqual(new Uint8Array(await served.arrayBuffer()), UPDATE_BODY)

		clock += 31
		assert.equal((await publish()).status, 204)
		assert.ok(env.UPDATES.store.has(`b:${owner.id}`))
		assert.deepEqual(env.UPDATES.deletes, [])

		clock += 31
		assert.equal((await publish({ headers: { 'x-monolith-bundle': 'none' } })).status, 204)
		assert.deepEqual(env.UPDATES.deletes, [`b:${owner.id}`])
		const gone = await send(new Request(`${BASE}/v1/${owner.id}/bundle`))
		assert.equal(gone.status, 404)
	})

	it('rejects a bundle header that does not fit the body', async () => {
		for (const value of ['0', '999', 'abc', '-1', '1.5']) {
			const response = await publish({ headers: { 'x-monolith-bundle': value } })
			assert.equal(response.status, 400, value)
		}
		assert.equal(env.UPDATES.puts.length, 0)
	})

	it('sets a 60 day expirationTtl on every content and registration write', async () => {
		await publish({ bundle: BUNDLE_BODY })
		const contentPuts = env.UPDATES.puts.filter(
			(put) => !put.key.startsWith('reg:') && !put.key.startsWith('bytes:'),
		)
		assert.deepEqual(contentPuts.map((put) => put.key).sort(), [
			`b:${owner.id}`,
			`k:${owner.id}`,
			`u:${owner.id}`,
		])
		for (const put of contentPuts) assert.equal(put.expirationTtl, TTL)
		const counters = env.UPDATES.puts.filter(
			(put) => put.key.startsWith('reg:') || put.key.startsWith('bytes:'),
		)
		assert.equal(counters.length, 2)
		for (const counter of counters) assert.equal(counter.expirationTtl, 172800)
	})

	it('costs three kv writes per publish after registration', async () => {
		await publish()
		clock += 31
		const before = env.UPDATES.puts.length
		await publish({ body: encoder.encode('{"version":"1.0.1"}') })
		assert.equal(env.UPDATES.puts.length - before, 3)
	})

	it('answers 404 for missing, expired, unknown routes and invalid ids', async () => {
		const get = (path) => send(new Request(`${BASE}${path}`))
		assert.equal((await get(`/v1/${owner.id}/update`)).status, 404)
		await publish()
		assert.equal((await get(`/v1/${owner.id}/update`)).status, 200)
		env.UPDATES.expire(`u:${owner.id}`)
		assert.equal((await get(`/v1/${owner.id}/update`)).status, 404)
		assert.equal((await get(`/v1/${owner.id}/bundle`)).status, 404)
		assert.equal((await get(`/v1/${owner.id}/touch`)).status, 404)
		assert.equal((await get(`/v1/${owner.id}/other`)).status, 404)
		assert.equal((await get(`/v1/${owner.id}/update/`)).status, 404)
		assert.equal((await get(`/v1/${owner.id.slice(1)}/update`)).status, 404)
		assert.equal((await get(`/v1/${owner.id}x/update`)).status, 404)
		assert.equal((await get(`/v1/${owner.id.slice(0, 21)}B/update`)).status, 404)
		assert.equal((await get(`/v2/${owner.id}/update`)).status, 404)
		assert.equal((await get('/')).status, 404)
		const wrongMethods = [
			['POST', 'update'],
			['DELETE', 'update'],
			['PUT', 'bundle'],
			['DELETE', 'bundle'],
			['POST', 'touch'],
			['PATCH', 'bundle'],
		]
		for (const [method, what] of wrongMethods) {
			const response = await send(new Request(`${BASE}/v1/${owner.id}/${what}`, { method }))
			assert.equal(response.status, 404)
		}
	})

	it('returns 429 with Retry-After when the ip limiter rejects', async () => {
		env.RATE_WRITE.allow = false
		const write = await publish({ ip: '198.51.100.9' })
		assert.equal(write.status, 429)
		assert.equal(write.headers.get('retry-after'), '60')
		assert.deepEqual(env.RATE_WRITE.calls, ['198.51.100.9'])
		assert.equal(env.UPDATES.puts.length, 0)

		env.RATE_READ.allow = false
		const read = await send(
			new Request(`${BASE}/v1/${owner.id}/update`, { headers: { 'cf-connecting-ip': '198.51.100.10' } }),
		)
		assert.equal(read.status, 429)
		assert.ok(Number(read.headers.get('retry-after')) > 0)
		assert.deepEqual(env.RATE_READ.calls, ['198.51.100.10'])
	})

	it('works without rate limit bindings', async () => {
		env = { UPDATES: env.UPDATES }
		assert.equal((await publish()).status, 204)
		assert.equal((await send(new Request(`${BASE}/v1/${owner.id}/update`))).status, 200)
	})

	it('enforces a 30 second minimum between writes of one id', async () => {
		assert.equal((await publish()).status, 204)
		clock += 10
		const early = await publish({ timestamp: clock })
		assert.equal(early.status, 429)
		assert.equal(early.headers.get('retry-after'), '20')
		clock += 20
		assert.equal((await publish()).status, 204)
	})

	it('maps a kv write 429 to 429 with Retry-After 2', async () => {
		const put = env.UPDATES.put.bind(env.UPDATES)
		env.UPDATES.put = async (key, value, options) => {
			if (key.startsWith('k:')) throw new Error('KV PUT failed: 429 Too Many Requests')
			return put(key, value, options)
		}
		const response = await publish()
		assert.equal(response.status, 429)
		assert.equal(response.headers.get('retry-after'), '2')
	})

	it('caps writes per id at 50 per UTC day and resets at midnight', async () => {
		for (let index = 0; index < 50; index += 1) {
			assert.equal((await publish()).status, 204, `write ${index + 1}`)
			clock += 31
		}
		const blocked = await publish()
		assert.equal(blocked.status, 429)
		assert.equal(Number(blocked.headers.get('retry-after')), 86400 - (clock % 86400))
		clock = Date.UTC(2027, 0, 16, 0, 0, 5) / 1000
		assert.equal((await publish()).status, 204)
		assert.equal(env.UPDATES.store.get(`k:${owner.id}`).metadata.n, 1)
	})

	it('caps new registrations per UTC day but lets known ids keep writing', async () => {
		assert.equal((await publish()).status, 204)
		await env.UPDATES.put('reg:20270115', '100', { expirationTtl: 172800 })
		const newcomer = await createIdentity()
		const refused = await send(await signedRequest(newcomer, 'PUT', 'update', { body: UPDATE_BODY }))
		assert.equal(refused.status, 429)
		assert.ok(Number(refused.headers.get('retry-after')) > 0)
		assert.equal(env.UPDATES.store.has(`k:${newcomer.id}`), false)
		clock += 31
		assert.equal((await publish()).status, 204)
	})

	it('caps the bytes stored per UTC day and resets at midnight', async () => {
		const limit = 16 * 1024 * 1024
		await env.UPDATES.put('bytes:20270115', String(limit - UPDATE_BODY.byteLength + 1), {
			expirationTtl: 172800,
		})
		const refused = await publish()
		assert.equal(refused.status, 429)
		assert.equal(Number(refused.headers.get('retry-after')), 86400 - (clock % 86400))
		assert.equal(env.UPDATES.store.has(`u:${owner.id}`), false)
		clock = Date.UTC(2027, 0, 16, 0, 0, 5) / 1000
		assert.equal((await publish()).status, 204)
	})

	it('does not leak request data to the console', async () => {
		const original = console.log
		let logged = 0
		console.log = () => {
			logged += 1
		}
		try {
			await publish()
			await send(new Request(`${BASE}/v1/${owner.id}/update`))
		} finally {
			console.log = original
		}
		assert.equal(logged, 0)
	})
})
