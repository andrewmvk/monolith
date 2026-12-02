import { ref } from 'vue'

const MAX_LINES = 400
const MAX_TAIL_CHARS = 16 * 1024

interface RecentLog {
	lines: string[]
	total: number
}

const logs = ref<Record<string, RecentLog>>({})

export function recentLog(serverId: string): RecentLog {
	return logs.value[serverId] ?? { lines: [], total: 0 }
}

export function pushRecentLog(serverId: string, lines: string[], reset: boolean) {
	const current = reset ? { lines: [], total: 0 } : recentLog(serverId)
	logs.value = {
		...logs.value,
		[serverId]: {
			lines: [...current.lines, ...lines].slice(-MAX_LINES),
			total: current.total + lines.length,
		},
	}
}

export function linesSince(serverId: string, total: number): string[] {
	const current = recentLog(serverId)
	return current.lines.slice(-Math.max(0, current.total - total))
}

export function lastLogLines(serverId: string, count: number): string[] {
	const picked: string[] = []
	let chars = 0
	for (const line of recentLog(serverId).lines.slice(-count).reverse()) {
		chars += line.length + 1
		if (chars > MAX_TAIL_CHARS) break
		picked.unshift(line)
	}
	return picked
}
