interface MemoEntry<V> {
	stamp: string
	value: V
}

/**
 * Remembers what `compute` returned for an object for as long as the object and its stamp stay the
 * same. Lists that are replaced after a change keep the objects that did not change, so rows built
 * from them keep their identity and the table skips them. `stamp` is whatever else the result
 * depends on, such as the language.
 */
export function memoizePerItem<K extends object, V>(
	compute: (item: K) => V,
	stamp: (item: K) => string,
) {
	const entries = new WeakMap<K, MemoEntry<V>>()

	function get(item: K): V {
		const current = stamp(item)
		const entry = entries.get(item)
		if (entry && entry.stamp === current) return entry.value
		const value = compute(item)
		entries.set(item, { stamp: current, value })
		return value
	}

	return { get }
}
