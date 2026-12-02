import type { ServerStats, ServerStatsSample } from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, ref, watch } from 'vue'

import type { SshServerMetrics } from '@/platform/app-lib/ssh-console/types'

import { injectSshServerPage } from '../pages/context'
import { sshServerMetricsQueryOptions } from './queries'

const HISTORY_SIZE = 30

function toSample(metrics: SshServerMetrics): ServerStatsSample {
	return {
		cpu_percent: metrics.cpu_percent,
		ram_usage_bytes: metrics.ram_usage_bytes,
		ram_total_bytes: metrics.ram_total_bytes,
		storage_usage_bytes: metrics.storage_usage_bytes ?? 0,
		storage_total_bytes: 0,
	}
}

function pushBounded(history: number[], value: number) {
	return [...history, value].slice(-HISTORY_SIZE)
}

/**
 * The CPU, memory and storage of the server, in the shape the Hosting overview cards take. The
 * host only reports the current load, so the graphs are the last readings kept here. While the
 * page that uses this is open the load is polled; `available` is false when the host does not
 * offer it, and the page falls back to other cards.
 */
export function useSshServerStats() {
	const { server } = injectSshServerPage()
	const serverId = computed(() => server.value?.id ?? '')

	const query = useQuery(
		computed(() => sshServerMetricsQueryOptions(serverId.value, server.value !== undefined)),
	)

	const cpuHistory = ref<number[]>([])
	const ramHistory = ref<number[]>([])

	watch(serverId, () => {
		cpuHistory.value = []
		ramHistory.value = []
	})

	watch(
		() => query.dataUpdatedAt.value,
		() => {
			const metrics = query.data.value
			if (!metrics?.available) return
			cpuHistory.value = pushBounded(cpuHistory.value, metrics.cpu_percent)
			ramHistory.value = pushBounded(
				ramHistory.value,
				(metrics.ram_usage_bytes / (metrics.ram_total_bytes || 1)) * 100,
			)
		},
	)

	const available = computed(() => query.data.value?.available === true)

	const stats = computed<ServerStats | undefined>(() => {
		const metrics = query.data.value
		if (!metrics?.available) return undefined
		const current = toSample(metrics)
		return {
			current,
			past: current,
			graph: { cpu: cpuHistory.value, ram: ramHistory.value },
		}
	})

	return {
		/** The host reports the load of the server. */
		available,
		/** The first reading is still on its way. */
		pending: computed(() => query.isPending.value && query.fetchStatus.value !== 'idle'),
		stats,
	}
}
