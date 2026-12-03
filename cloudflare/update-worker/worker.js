const REQUEST_PREFIX = 'monolith-update-v1\n'
const DOCUMENT_PREFIX = 'monolith-update-v1-doc\n'

const MAX_UPDATE_BYTES = 1024 * 1024
const MAX_BUNDLE_BYTES = 3 * 1024 * 1024
const MAX_STORED_BYTES_PER_DAY = 16 * 1024 * 1024
const CONTENT_TTL_SECONDS = 60 * 24 * 60 * 60
const COUNTER_TTL_SECONDS = 2 * 24 * 60 * 60
const MAX_CLOCK_SKEW_SECONDS = 300
const MIN_WRITE_INTERVAL_SECONDS = 30
const MAX_WRITES_PER_DAY = 50
const MAX_NEW_IDS_PER_DAY = 100
const RATE_LIMIT_RETRY_SECONDS = 60
const READ_CACHE_TTL_SECONDS = 60

const ROUTE_PATTERN = /^\/v1\/([A-Za-z0-9_-]{21}[AQgw])\/(update|bundle)$/
const BUNDLE_HEADER = 'x-monolith-bundle'
const KEY_LENGTH = 43
const SIGNATURE_LENGTH = 86
const TIMESTAMP_PATTERN = /^[0-9]{1,12}$/

const METHODS = {
	update: ['GET', 'PUT'],
	bundle: ['GET'],
}

const encoder = new TextEncoder()

function respond(status, body, headers = {}) {
	return new Response(body, { status, headers: { 'cache-control': 'no-store', ...headers } })
}

function fail(status, message, headers = {}) {
	return respond(status, JSON.stringify({ error: message }), {
		'content-type': 'application/json',
		...headers,
	})
}

function tooMany(seconds) {
	return fail(429, 'too many requests', { 'retry-after': String(Math.max(1, Math.ceil(seconds))) })
}

export function toBase64Url(bytes) {
	let text = ''
	for (const byte of bytes) text += String.fromCharCode(byte)
	return btoa(text).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

export function fromBase64Url(text) {
	if (!/^[A-Za-z0-9_-]+$/.test(text)) return null
	const padded = text.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (text.length % 4)) % 4)
	try {
		const bytes = Uint8Array.from(atob(padded), (character) => character.charCodeAt(0))
		return toBase64Url(bytes) === text ? bytes : null
	} catch {
		return null
	}
}

async function sha256(bytes) {
	return new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
}

function toHex(bytes) {
	return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')
}

export async function serviceId(publicKey) {
	return toBase64Url((await sha256(publicKey)).slice(0, 16))
}

async function verifySignature(publicKey, signature, message) {
	try {
		const key = await crypto.subtle.importKey('raw', publicKey, { name: 'Ed25519' }, false, [
			'verify',
		])
		return await crypto.subtle.verify({ name: 'Ed25519' }, key, signature, encoder.encode(message))
	} catch {
		return false
	}
}

function parseBundleHeader(text) {
	if (text === null) return { change: 'keep', length: 0 }
	if (text === 'none') return { change: 'drop', length: 0 }
	if (!/^[0-9]{1,8}$/.test(text)) return null
	const length = Number(text)
	if (length === 0 || length > MAX_BUNDLE_BYTES) return null
	return { change: 'replace', length }
}

function parseHeaders(request) {
	const keyText = request.headers.get('x-monolith-key') ?? ''
	const timestampText = request.headers.get('x-monolith-timestamp') ?? ''
	const signatureText = request.headers.get('x-monolith-signature') ?? ''
	const documentText = request.headers.get('x-monolith-doc-signature') ?? ''
	if (keyText.length !== KEY_LENGTH || signatureText.length !== SIGNATURE_LENGTH) return null
	if (!TIMESTAMP_PATTERN.test(timestampText)) return null
	if (documentText.length !== SIGNATURE_LENGTH) return null
	const publicKey = fromBase64Url(keyText)
	const signature = fromBase64Url(signatureText)
	const documentSignature = fromBase64Url(documentText)
	if (publicKey?.length !== 32 || signature?.length !== 64) return null
	if (documentSignature?.length !== 64) return null
	return {
		keyText,
		publicKey,
		timestampText,
		timestamp: Number(timestampText),
		signature,
		documentText,
		documentSignature,
	}
}

async function readCapped(request, limit) {
	if (!request.body) return new Uint8Array(0)
	const reader = request.body.getReader()
	const chunks = []
	let total = 0
	for (;;) {
		const { done, value } = await reader.read()
		if (done) break
		total += value.byteLength
		if (total > limit) {
			await reader.cancel()
			return null
		}
		chunks.push(value)
	}
	const bytes = new Uint8Array(total)
	let offset = 0
	for (const chunk of chunks) {
		bytes.set(chunk, offset)
		offset += chunk.byteLength
	}
	return bytes
}

function dayStamp(now) {
	return new Date(now * 1000).toISOString().slice(0, 10).replaceAll('-', '')
}

function secondsUntilMidnight(now) {
	return 86400 - (now % 86400)
}

function writeAllowance(meta, now) {
	const day = dayStamp(now)
	if (!meta) return { allowed: true, day, count: 1 }
	const wait = (meta.w ?? 0) + MIN_WRITE_INTERVAL_SECONDS - now
	if (wait > 0) return { allowed: false, wait }
	const count = meta.d === day ? (meta.n ?? 0) + 1 : 1
	if (count > MAX_WRITES_PER_DAY) return { allowed: false, wait: secondsUntilMidnight(now) }
	return { allowed: true, day, count }
}

async function limited(binding, request) {
	if (!binding) return false
	const key = request.headers.get('cf-connecting-ip') ?? 'unknown'
	const { success } = await binding.limit({ key })
	return !success
}

async function handleRead(env, id, what) {
	if (what === 'update') {
		const stored = await env.UPDATES.getWithMetadata(`u:${id}`, {
			type: 'arrayBuffer',
			cacheTtl: READ_CACHE_TTL_SECONDS,
		})
		if (!stored.value) return fail(404, 'not found')
		return respond(200, stored.value, {
			'content-type': 'application/json',
			'x-monolith-signature': stored.metadata?.s ?? '',
		})
	}
	const stored = await env.UPDATES.get(`b:${id}`, {
		type: 'arrayBuffer',
		cacheTtl: READ_CACHE_TTL_SECONDS,
	})
	if (!stored) return fail(404, 'not found')
	return respond(200, stored, { 'content-type': 'application/zip' })
}

async function handlePublish(request, env, id, path, now) {
	const bundleText = request.headers.get(BUNDLE_HEADER)
	const bundle = parseBundleHeader(bundleText)
	if (!bundle) return fail(400, 'invalid headers')
	const limit = MAX_UPDATE_BYTES + (bundle.change === 'replace' ? MAX_BUNDLE_BYTES : 0)

	const declared = request.headers.get('content-length')
	if (declared !== null && Number(declared) > limit) return fail(413, 'the body is too large')

	const auth = parseHeaders(request)
	if (!auth) return fail(400, 'invalid headers')
	if (id !== (await serviceId(auth.publicKey))) return fail(403, 'the key does not match the id')
	if (Math.abs(now - auth.timestamp) > MAX_CLOCK_SKEW_SECONDS) {
		return fail(401, 'the timestamp is too far from the server time')
	}

	const body = await readCapped(request, limit)
	if (!body) return fail(413, 'the body is too large')
	if (bundle.change === 'replace' && bundle.length >= body.byteLength) {
		return fail(400, 'invalid headers')
	}

	const message = `${REQUEST_PREFIX}PUT
${path}
${auth.timestampText}
${toHex(await sha256(body))}`
	if (!(await verifySignature(auth.publicKey, auth.signature, message))) {
		return fail(401, 'the signature is not valid')
	}

	const document = body.subarray(0, body.byteLength - bundle.length)
	if (document.byteLength > MAX_UPDATE_BYTES) return fail(413, 'the body is too large')
	const documentMessage = `${DOCUMENT_PREFIX}${id}
${toHex(await sha256(document))}`
	if (!(await verifySignature(auth.publicKey, auth.documentSignature, documentMessage))) {
		return fail(400, 'the document signature is not valid')
	}

	const registration = await env.UPDATES.getWithMetadata(`k:${id}`, 'text')
	const meta = registration.value === null ? null : (registration.metadata ?? {})
	const isNew = meta === null
	if (!isNew) {
		if (registration.value !== auth.keyText) return fail(403, 'the id belongs to another key')
		if (auth.timestamp <= (meta.t ?? 0)) return fail(409, 'the timestamp is not newer')
	}
	const allowance = writeAllowance(meta, now)
	if (!allowance.allowed) return tooMany(allowance.wait)

	const bytesKey = `bytes:${allowance.day}`
	const storedToday = Number((await env.UPDATES.get(bytesKey, 'text')) ?? '0')
	if (storedToday + body.byteLength > MAX_STORED_BYTES_PER_DAY) {
		return tooMany(secondsUntilMidnight(now))
	}
	let counterKey = null
	let counterValue = 0
	if (isNew) {
		counterKey = `reg:${allowance.day}`
		counterValue = Number((await env.UPDATES.get(counterKey, 'text')) ?? '0')
		if (counterValue >= MAX_NEW_IDS_PER_DAY) return tooMany(secondsUntilMidnight(now))
	}

	if (bundle.change === 'replace') {
		const archive = body.slice(body.byteLength - bundle.length)
		await env.UPDATES.put(`b:${id}`, archive.buffer, { expirationTtl: CONTENT_TTL_SECONDS })
	} else if (bundle.change === 'drop') {
		await env.UPDATES.delete(`b:${id}`)
	}
	await env.UPDATES.put(`u:${id}`, document.slice().buffer, {
		expirationTtl: CONTENT_TTL_SECONDS,
		metadata: { s: auth.documentText },
	})
	await env.UPDATES.put(`k:${id}`, auth.keyText, {
		expirationTtl: CONTENT_TTL_SECONDS,
		metadata: { t: auth.timestamp, w: now, d: allowance.day, n: allowance.count },
	})
	await env.UPDATES.put(bytesKey, String(storedToday + body.byteLength), {
		expirationTtl: COUNTER_TTL_SECONDS,
	})
	if (isNew) {
		await env.UPDATES.put(counterKey, String(counterValue + 1), {
			expirationTtl: COUNTER_TTL_SECONDS,
		})
	}
	return respond(204, null)
}

export default {
	async fetch(request, env) {
		try {
			const path = new URL(request.url).pathname
			const match = ROUTE_PATTERN.exec(path)
			if (!match || !METHODS[match[2]].includes(request.method)) return fail(404, 'not found')
			const [, id, what] = match

			const isRead = request.method === 'GET'
			if (await limited(isRead ? env.RATE_READ : env.RATE_WRITE, request)) {
				return tooMany(RATE_LIMIT_RETRY_SECONDS)
			}
			if (isRead) return await handleRead(env, id, what)
			return await handlePublish(request, env, id, path, Math.floor(Date.now() / 1000))
		} catch (error) {
			if (/\b429\b/.test(String(error?.message))) return tooMany(2)
			return fail(503, 'storage unavailable')
		}
	},
}
