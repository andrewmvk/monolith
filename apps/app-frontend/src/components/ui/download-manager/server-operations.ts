import { reactive, ref } from 'vue'

import type { SshTransferProgress } from '@/platform/app-lib/ssh-files/types'

export interface ServerOperationTask {
	id: string
	serverName: string
	iconUrl: string | null
	/** What is being done, such as "Uploading 3 files". */
	label: string
	status: 'running' | 'succeeded' | 'failed' | 'canceled'
	currentFile: string | null
	doneBytes: number
	totalBytes: number
	rate: number
	lastRead: number
	createdAt: string
	finishedAt?: string
	error?: string
	canCancel: boolean
	canceling: boolean
	cancel: () => Promise<void>
}

/** The transfers and installs that run on a self-hosted server, shown in the download manager. */
export const serverOperations = ref(new Map<string, ServerOperationTask>())

export function trackServerOperation(options: {
	id: string
	serverName: string
	iconUrl?: string | null
	label: string
	/** Stops the operation. Operations without it cannot be cancelled. */
	onCancel?: () => Promise<void>
}) {
	const task = reactive<ServerOperationTask>({
		id: options.id,
		serverName: options.serverName,
		iconUrl: options.iconUrl ?? null,
		label: options.label,
		status: 'running',
		currentFile: null,
		doneBytes: 0,
		totalBytes: 0,
		rate: 0,
		lastRead: performance.now(),
		createdAt: new Date().toISOString(),
		canCancel: !!options.onCancel,
		canceling: false,
		async cancel() {
			if (task.status !== 'running' || task.canceling || !options.onCancel) return
			task.canceling = true
			try {
				await options.onCancel()
			} finally {
				task.canceling = false
			}
		},
	})
	serverOperations.value.set(task.id, task)
	let previousBytes = 0
	let previousTime = performance.now()

	function finish(status: ServerOperationTask['status']) {
		task.status = status
		task.finishedAt = new Date().toISOString()
		task.rate = 0
		task.canceling = false
	}

	return {
		update(progress: SshTransferProgress) {
			if (task.status !== 'running') return
			const now = performance.now()
			if (progress.bytes_done < previousBytes) {
				task.rate = 0
			} else if (progress.bytes_done > previousBytes) {
				const rate =
					((progress.bytes_done - previousBytes) * 1000) / Math.max(1, now - previousTime)
				task.rate = task.rate ? task.rate * 0.6 + rate * 0.4 : rate
				task.lastRead = now
			}
			task.currentFile = progress.current_file
			task.doneBytes = progress.bytes_done
			task.totalBytes = progress.bytes_total
			previousBytes = progress.bytes_done
			previousTime = now
		},
		succeed() {
			finish('succeeded')
		},
		fail(error: string) {
			task.error = error
			finish('failed')
		},
		canceled() {
			finish('canceled')
		},
		discard() {
			serverOperations.value.delete(task.id)
		},
	}
}

export function getServerOperationRate(task: ServerOperationTask, now: number) {
	return task.status === 'running' && !task.canceling && now - task.lastRead < 5000 ? task.rate : 0
}
