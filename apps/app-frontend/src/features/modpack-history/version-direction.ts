export type VersionDirection = 'up' | 'down' | 'same' | 'unknown'

const TOKEN = /\d+|[a-zA-Z]+/g

/**
 * Orders two version names by their numbers, the way people read them: 1.10 comes after 1.9, and
 * a name that continues with letters (1.2-beta) comes before the one that stops (1.2).
 */
function compareNames(a: string, b: string): number {
	const left = a.match(TOKEN) ?? []
	const right = b.match(TOKEN) ?? []
	const length = Math.max(left.length, right.length)
	for (let index = 0; index < length; index++) {
		const x = left[index]
		const y = right[index]
		if (x === undefined) return /^\d/.test(y) ? -1 : 1
		if (y === undefined) return /^\d/.test(x) ? 1 : -1
		const numeric = /^\d/.test(x) && /^\d/.test(y)
		if (numeric) {
			const difference = Number(x) - Number(y)
			if (difference !== 0) return Math.sign(difference)
		} else if (x !== y) {
			const word = x.toLowerCase().localeCompare(y.toLowerCase())
			if (word !== 0) return word
		}
	}
	return 0
}

/** Whether `to` is a newer or an older version than `from`, from their names alone. */
export function versionDirection(
	from: string | null | undefined,
	to: string | null | undefined,
): VersionDirection {
	if (!from || !to) return 'unknown'
	if (from === to) return 'same'
	const order = compareNames(from, to)
	if (order === 0) return 'unknown'
	return order < 0 ? 'up' : 'down'
}
