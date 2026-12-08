const UPSTREAM = 'https://api.curseforge.com'
const GAME_ID = '432'

const MAX_BODY_BYTES = 64 * 1024
const MAX_IDS = 1000
const MAX_FINGERPRINTS = 2000
const MAX_PAGE_SIZE = 50
const MAX_RESULT_WINDOW = 10000
const MAX_RESPONSE_BYTES = 8 * 1024 * 1024
const MAX_U32 = 4294967295
const RATE_LIMIT_RETRY_SECONDS = 10
const DEFAULT_RETRY_SECONDS = 5

const CACHE_ORIGIN = 'https://cache.monolith.invalid'
const SEARCH_TTL_SECONDS = 300
const PROJECT_TTL_SECONDS = 600
const CATEGORY_TTL_SECONDS = 3600
const BATCH_TTL_SECONDS = 300

const encoder = new TextEncoder()

const INTEGER = (value) => /^[0-9]{1,10}$/.test(value) && Number(value) <= MAX_U32
const WORD = (value) => /^[0-9A-Za-z._+\- ]{1,32}$/.test(value)
const INTEGER_LIST = (value) => {
	const list = parseJson(value)
	return (
		Array.isArray(list) &&
		list.length >= 1 &&
		list.length <= 20 &&
		list.every((item) => Number.isInteger(item) && item >= 0 && item <= MAX_U32)
	)
}
const WORD_LIST = (value) => {
	const list = parseJson(value)
	return (
		Array.isArray(list) &&
		list.length >= 1 &&
		list.length <= 20 &&
		list.every((item) => typeof item === 'string' && WORD(item))
	)
}
const TEXT = (value) =>
	value.length >= 1 && value.length <= 100 && !/[\u0000-\u001f\u007f]/.test(value)

const SEARCH_PARAMS = {
	gameId: (value) => value === GAME_ID,
	classId: INTEGER,
	categoryId: INTEGER,
	categoryIds: INTEGER_LIST,
	gameVersion: WORD,
	gameVersions: WORD_LIST,
	modLoaderType: INTEGER,
	modLoaderTypes: INTEGER_LIST,
	searchFilter: TEXT,
	sortField: INTEGER,
	sortOrder: (value) => value === 'asc' || value === 'desc',
	index: INTEGER,
	pageSize: INTEGER,
}
const FILE_PARAMS = { index: INTEGER, pageSize: INTEGER, gameVersion: WORD }
const CATEGORY_PARAMS = { gameId: (value) => value === GAME_ID, classId: INTEGER }

function ids(value, limit) {
	if (!Array.isArray(value) || value.length < 1 || value.length > limit) return null
	if (!value.every((item) => Number.isInteger(item) && item >= 0 && item <= MAX_U32)) return null
	return [...new Set(value)].sort((a, b) => a - b)
}

function modsBody(body) {
	const modIds = ids(body?.modIds, MAX_IDS)
	if (!modIds) return null
	if (body.filterPcOnly !== undefined && typeof body.filterPcOnly !== 'boolean') return null
	return { modIds, filterPcOnly: body.filterPcOnly === true }
}

function filesBody(body) {
	const fileIds = ids(body?.fileIds, MAX_IDS)
	return fileIds ? { fileIds } : null
}

function fingerprintsBody(body) {
	const fingerprints = ids(body?.fingerprints, MAX_FINGERPRINTS)
	return fingerprints ? { fingerprints } : null
}

/**
 * The only requests that are passed on. Each route says which query
 * parameters it takes, the shape of its body and how long answers are kept.
 * `forbidden` marks the route whose 403 is a real answer: the author of the
 * file blocks downloads from other sites.
 */
const ROUTES = [
	{
		method: 'GET',
		pattern: /^\/v1\/mods\/search$/,
		params: SEARCH_PARAMS,
		required: ['gameId'],
		ttl: SEARCH_TTL_SECONDS,
	},
	{ method: 'GET', pattern: /^\/v1\/mods\/[0-9]{1,10}$/, params: {}, ttl: PROJECT_TTL_SECONDS },
	{
		method: 'GET',
		pattern: /^\/v1\/mods\/[0-9]{1,10}\/files$/,
		params: FILE_PARAMS,
		ttl: PROJECT_TTL_SECONDS,
	},
	{
		method: 'GET',
		pattern: /^\/v1\/mods\/[0-9]{1,10}\/files\/[0-9]{1,10}\/download-url$/,
		params: {},
		ttl: PROJECT_TTL_SECONDS,
		forbidden: true,
	},
	{
		method: 'GET',
		pattern: /^\/v1\/mods\/[0-9]{1,10}\/description$/,
		params: {},
		ttl: PROJECT_TTL_SECONDS,
	},
	{
		method: 'GET',
		pattern: /^\/v1\/categories$/,
		params: CATEGORY_PARAMS,
		required: ['gameId'],
		ttl: CATEGORY_TTL_SECONDS,
	},
	{ method: 'POST', pattern: /^\/v1\/mods$/, body: modsBody, ttl: BATCH_TTL_SECONDS },
	{ method: 'POST', pattern: /^\/v1\/mods\/files$/, body: filesBody, ttl: BATCH_TTL_SECONDS },
	{
		method: 'POST',
		pattern: new RegExp(`^/v1/fingerprints/${GAME_ID}$`),
		body: fingerprintsBody,
		ttl: BATCH_TTL_SECONDS,
	},
]

function parseJson(text) {
	try {
		return JSON.parse(text)
	} catch {
		return null
	}
}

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

function toHex(bytes) {
	return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')
}

async function sha256Hex(text) {
	return toHex(new Uint8Array(await crypto.subtle.digest('SHA-256', encoder.encode(text))))
}

async function limited(binding, key) {
	if (!binding) return false
	const { success } = await binding.limit({ key })
	return !success
}

/**
 * The query of a request as the API should get it: only the parameters of the
 * route, each checked and in a fixed order. `null` when anything is off.
 */
function cleanQuery(route, searchParams) {
	const accepted = route.params ?? {}
	const seen = new Set()
	for (const name of searchParams.keys()) {
		if (!Object.hasOwn(accepted, name) || seen.has(name)) return null
		seen.add(name)
	}
	for (const name of route.required ?? []) {
		if (!seen.has(name)) return null
	}
	const clean = new URLSearchParams()
	for (const name of Object.keys(accepted).sort()) {
		if (!seen.has(name)) continue
		const value = searchParams.get(name)
		if (!accepted[name](value)) return null
		clean.set(name, value)
	}
	const pageSize = Number(clean.get('pageSize') ?? MAX_PAGE_SIZE)
	const index = Number(clean.get('index') ?? 0)
	if (pageSize < 1 || pageSize > MAX_PAGE_SIZE) return null
	if (index + pageSize > MAX_RESULT_WINDOW) return null
	return clean
}

async function readBody(request) {
	const declared = request.headers.get('content-length')
	if (declared !== null && Number(declared) > MAX_BODY_BYTES) return { tooLarge: true }
	const text = await request.text()
	if (encoder.encode(text).byteLength > MAX_BODY_BYTES) return { tooLarge: true }
	return { value: parseJson(text) }
}

/**
 * What to send to the API for a request, or the response that refuses it.
 */
async function prepare(route, url, request) {
	if (route.method === 'GET') {
		const query = cleanQuery(route, url.searchParams)
		if (!query) return { refusal: fail(400, 'invalid request') }
		const search = query.size ? `?${query.toString().replace(/\+/g, '%20')}` : ''
		return { target: `${url.pathname}${search}`, cacheName: `get${url.pathname}${search}` }
	}
	if (url.search) return { refusal: fail(400, 'invalid request') }
	const read = await readBody(request)
	if (read.tooLarge) return { refusal: fail(413, 'the body is too large') }
	const body = read.value && route.body(read.value)
	if (!body) return { refusal: fail(400, 'invalid request') }
	const text = JSON.stringify(body)
	return {
		target: url.pathname,
		body: text,
		cacheName: `post${url.pathname}/${await sha256Hex(text)}`,
	}
}

function answerFor(route, upstream, bytes) {
	const status = upstream.status
	if (status >= 200 && status < 300) {
		return respond(status, bytes, { 'content-type': 'application/json' })
	}
	if (status === 429) {
		const wait = Number(upstream.headers.get('retry-after'))
		return tooMany(Number.isFinite(wait) && wait > 0 ? wait : DEFAULT_RETRY_SECONDS)
	}
	if (status === 404) return fail(404, 'not found')
	if (status === 400) return fail(400, 'invalid request')
	if (status === 403 && route.forbidden) return fail(403, 'forbidden')
	return fail(502, 'the service did not accept the request')
}

async function forward(route, prepared, env, ctx) {
	const cache = globalThis.caches?.default
	const cacheRequest = new Request(`${CACHE_ORIGIN}/${prepared.cacheName}`)
	const hit = await cache?.match(cacheRequest)
	if (hit) return respond(200, await hit.arrayBuffer(), { 'content-type': 'application/json' })

	const init = {
		method: route.method,
		headers: {
			accept: 'application/json',
			'user-agent': 'monolith-curseforge-proxy',
			'x-api-key': env.CURSEFORGE_API_KEY,
		},
	}
	if (prepared.body !== undefined) {
		init.headers['content-type'] = 'application/json'
		init.body = prepared.body
	}
	if (route.method === 'GET') {
		init.cf = { cacheTtlByStatus: { '200-299': route.ttl, '300-599': 0 } }
	}
	const upstream = await fetch(`${UPSTREAM}${prepared.target}`, init)
	const declared = Number(upstream.headers.get('content-length') ?? 0)
	if (declared > MAX_RESPONSE_BYTES) return fail(502, 'the answer is too large')
	const bytes = await upstream.arrayBuffer()
	if (bytes.byteLength > MAX_RESPONSE_BYTES) return fail(502, 'the answer is too large')

	if (cache && upstream.status === 200) {
		const stored = new Response(bytes.slice(0), {
			headers: { 'content-type': 'application/json', 'cache-control': `public, max-age=${route.ttl}` },
		})
		ctx?.waitUntil(cache.put(cacheRequest, stored))
	}
	return answerFor(route, upstream, bytes)
}

export default {
	async fetch(request, env, ctx) {
		try {
			const url = new URL(request.url)
			const route = ROUTES.find(
				(candidate) => candidate.method === request.method && candidate.pattern.test(url.pathname),
			)
			if (!route) return fail(404, 'not found')
			if (!env.CURSEFORGE_API_KEY) return fail(503, 'the service is not set up')

			const address = request.headers.get('cf-connecting-ip') ?? 'unknown'
			if ((await limited(env.RATE_IP, address)) || (await limited(env.RATE_ALL, 'all'))) {
				return tooMany(RATE_LIMIT_RETRY_SECONDS)
			}

			const prepared = await prepare(route, url, request)
			if (prepared.refusal) return prepared.refusal
			return await forward(route, prepared, env, ctx)
		} catch {
			return fail(502, 'the service could not be reached')
		}
	},
}
