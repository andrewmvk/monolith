import { reactive, ref } from 'vue'

import type { SshTransferProgress } from '@/platform/app-lib/ssh-files/types'

import { createRateTracker } from './download-transfer'

export interface ServerOperationTask {
	id: string
	serverName: string
	iconUrl: string | null
	/** What is being done, such as "Uploading 3 files". */
	label: string
	status: 'running' | 'succeeded' | 'failed' | 'canceled'
	currentFile: string | null
	phase: SshTransferProgress['phase']
	/** What `done` and `total` count: bytes of a transfer, or files of a phase that fetches many. */
	unit: SshTransferProgress['unit']
	done: number
	total: number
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
		phase: null,
		unit: 'bytes',
		done: 0,
		total: 0,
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
	const speed = createRateTracker()

	function finish(status: ServerOperationTask['status']) {
		task.status = status
		task.finishedAt = new Date().toISOString()
		task.rate = 0
		task.canceling = false
	}

	return {
		update(progress: SshTransferProgress) {
			if (task.status !== 'running') return
			const files = progress.unit === 'files'
			Object.assign(task, speed.update(progress.bytes_done, !files))
			task.currentFile = progress.current_file
			task.phase = progress.phase
			task.unit = progress.unit
			task.done = files ? progress.files_done : progress.bytes_done
			task.total = files ? progress.files_total : progress.bytes_total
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
