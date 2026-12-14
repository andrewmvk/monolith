const MAX_DEPTH = 6

/**
 * Whether two values hold the same data. Two functions count as equal, because hosts build fresh
 * callbacks (menu actions, link handlers) every time they map an item even when nothing about the
 * item changed. Only plain objects and arrays are compared by content.
 */
export function structurallyEqual(a: unknown, b: unknown, depth = MAX_DEPTH): boolean {
	if (Object.is(a, b)) return true
	if (typeof a === 'function' && typeof b === 'function') return true
	if (depth === 0 || typeof a !== 'object' || typeof b !== 'object' || !a || !b) return false

	if (Array.isArray(a)) {
		if (!Array.isArray(b) || a.length !== b.length) return false
		for (let i = 0; i < a.length; i++) {
			if (!structurallyEqual(a[i], b[i], depth - 1)) return false
		}
		return true
	}
	if (Array.isArray(b)) return false

	const prototype = Object.getPrototypeOf(a)
	if (prototype !== Object.getPrototypeOf(b) || (prototype !== Object.prototype && prototype)) {
		return false
	}

	const left = a as Record<string, unknown>
	const right = b as Record<string, unknown>
	const keys = Object.keys(left)
	if (keys.length !== Object.keys(right).length) return false
	for (const key of keys) {
		if (!(key in right) || !structurallyEqual(left[key], right[key], depth - 1)) return false
	}
	return true
}

/**
 * Keeps the objects of a rebuilt list when their data did not change, so memoized rows are not
 * rendered again for items that are the same as before. The returned function maps `source` to
 * `build(source)` and returns the previous result for an id whenever both the source and the
 * result are structurally equal to what was seen last time.
 */
export function createStableMapper<S, T>(getId: (source: S) => string, build: (source: S) => T) {
	let previous = new Map<string, { source: S; value: T }>()

	return (sources: S[]): T[] => {
		const next = new Map<string, { source: S; value: T }>()
		const values = sources.map((source) => {
			const id = getId(source)
			const built = build(source)
			const before = previous.get(id)
			const reused =
				before && structurallyEqual(before.source, source) && structurallyEqual(before.value, built)
					? before.value
					: built
			next.set(id, { source, value: reused })
			return reused
		})
		previous = next
		return values
	}
}
