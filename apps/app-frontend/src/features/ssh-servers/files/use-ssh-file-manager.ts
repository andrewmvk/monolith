import type {
	EditingFile,
	ExtractDryRunResult,
	FileItem,
	FileManagerContext,
	UploadState,
} from '@modrinth/ui'
import { commonMessages, defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useMutation, useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, ref, toValue, watch } from 'vue'

import { trackServerOperation } from '@/components/ui/download-manager/server-operations'
import {
	cancelSshOperation,
	createSshDirectory,
	createSshFile,
	deleteSshFile,
	downloadSshPath,
	dryRunSshExtract,
	extractSshArchive,
	readSshBytes,
	renameSshFile,
	uploadSshPaths,
	writeSshBytes,
	writeSshText,
} from '@/platform/app-lib/ssh-files/commands'
import type { SshFileEntry, SshTransferProgress } from '@/platform/app-lib/ssh-files/types'
import { joinLocalPath, pickLocalPaths, pickSavePath } from '@/platform/native-paths'

import { sshContentKeys } from '../content/queries'
import { describeSshError, useSshFailureNotifier } from '../error-messages'
import { sshServerKeys } from '../queries'
import { useSshOperationTracker } from '../use-operation-progress'
import { sshDirectoryQueryOptions, sshFileContentQueryOptions, sshFileKeys } from './queries'

const messages = defineMessages({
	notUtf8Title: {
		id: 'app.ssh-servers.files.not-utf8-title',
		defaultMessage: 'This file is not valid UTF-8',
	},
	notUtf8Text: {
		id: 'app.ssh-servers.files.not-utf8-text',
		defaultMessage:
			'Some characters were replaced so it can be read here. It cannot be saved from the editor, to avoid damaging it.',
	},
	downloading: {
		id: 'app.ssh-servers.files.downloading',
		defaultMessage: 'Downloading {name}',
	},
	uploading: {
		id: 'app.ssh-servers.files.uploading',
		defaultMessage: '{count, plural, one {Uploading {name}} other {Uploading # items}}',
	},
	extracting: {
		id: 'app.ssh-servers.files.extracting',
		defaultMessage: 'Extracting {name}',
	},
	uploadFinishedTitle: {
		id: 'app.ssh-servers.files.upload-finished-title',
		defaultMessage: 'Upload finished',
	},
	uploadFinishedText: {
		id: 'app.ssh-servers.files.upload-finished-text',
		defaultMessage:
			'{count, plural, one {{name} was} other {# items were}} uploaded to the server.',
	},
	extractFinishedTitle: {
		id: 'app.ssh-servers.files.extract-finished-title',
		defaultMessage: 'Extraction finished',
	},
	extractFinishedText: {
		id: 'app.ssh-servers.files.extract-finished-text',
		defaultMessage: '{name} was extracted on the server.',
	},
	downloadFinishedTitle: {
		id: 'app.ssh-servers.files.download-finished-title',
		defaultMessage: 'Download finished',
	},
	downloadFinishedText: {
		id: 'app.ssh-servers.files.download-finished-text',
		defaultMessage: 'Saved to {path}',
	},
	fileCreatedTitle: {
		id: 'app.ssh-servers.files.file-created-title',
		defaultMessage: 'File created',
	},
	folderCreatedTitle: {
		id: 'app.ssh-servers.files.folder-created-title',
		defaultMessage: 'Folder created',
	},
	createdText: {
		id: 'app.ssh-servers.files.created-text',
		defaultMessage: '"{name}" was created on the server.',
	},
	renamedTitle: {
		id: 'app.ssh-servers.files.renamed-title',
		defaultMessage: 'Renamed',
	},
	renamedText: {
		id: 'app.ssh-servers.files.renamed-text',
		defaultMessage: '"{from}" is now "{to}".',
	},
})

const IDLE_UPLOAD: UploadState = {
	isUploading: false,
	currentFileName: null,
	currentFileProgress: 0,
	uploadedBytes: 0,
	totalBytes: 0,
	completedFiles: 0,
	totalFiles: 0,
}

const IMAGE_TYPES: Record<string, string> = {
	png: 'image/png',
	jpg: 'image/jpeg',
	jpeg: 'image/jpeg',
	gif: 'image/gif',
	webp: 'image/webp',
	bmp: 'image/bmp',
	ico: 'image/x-icon',
	svg: 'image/svg+xml',
}

function normalizePath(path: string) {
	return `/${path.split('/').filter(Boolean).join('/')}`
}

function joinPath(directory: string, name: string) {
	return normalizePath(`${directory}/${name}`)
}

function parentPath(path: string) {
	return normalizePath(normalizePath(path).split('/').slice(0, -1).join('/'))
}

function baseName(path: string) {
	return path.split(/[\\/]/).filter(Boolean).pop() ?? path
}

function toFileItem(entry: SshFileEntry): FileItem {
	return {
		name: entry.name,
		type: entry.type,
		path: entry.path,
		modified: entry.modified,
		created: entry.created,
		size: entry.size,
		target: entry.target ?? undefined,
	}
}

/**
 * The files tab of a self-hosted server: implements the files layout's provider contract over the
 * server's SFTP session. Folder contents are TanStack queries. Transfers, deletions and
 * extractions run in app-lib; the download manager shows how far uploads, downloads and
 * extractions are and can stop them, and `uploadState` only tells the layout that an upload is
 * running. Items are never read-only, and nothing is offered that the server cannot do over SFTP:
 * archives can be extracted but not created, and the server cannot be restarted from here.
 */
export function useSshFileManager(
	serverId: MaybeRefOrGetter<string>,
	remoteRoot: MaybeRefOrGetter<string>,
	serverName: MaybeRefOrGetter<string>,
) {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()
	const { runTracked } = useSshOperationTracker()

	const currentPath = ref('/')
	const editingFile = ref<EditingFile | null>(null)
	const uploadState = ref<UploadState>({ ...IDLE_UPLOAD })
	const lossyPaths = new Set<string>()
	let uploadOperationId: string | null = null
	let browserUploadCancelled = false

	const directoryQuery = useQuery(
		computed(() => sshDirectoryQueryOptions(toValue(serverId), currentPath.value)),
	)
	const items = computed(() => (directoryQuery.data.value ?? []).map(toFileItem))

	watch(
		() => toValue(serverId),
		() => {
			currentPath.value = '/'
			editingFile.value = null
			lossyPaths.clear()
		},
	)

	function failureText(error: unknown) {
		return describeSshError(error, formatMessage)
	}

	function toError(error: unknown) {
		return new Error(failureText(error))
	}

	const notifyFailure = useSshFailureNotifier()

	/**
	 * Files in the content folders are the server's content, which keeps what it knows about them
	 * by their name, so a change here makes the content tab read the server again.
	 */
	function refresh() {
		void queryClient.invalidateQueries({ queryKey: sshContentKeys.all(toValue(serverId)) })
		queryClient.removeQueries({ queryKey: sshFileKeys.contents(toValue(serverId)) })
		return queryClient.invalidateQueries({ queryKey: sshFileKeys.directories(toValue(serverId)) })
	}

	function navigateTo(path: string) {
		currentPath.value = normalizePath(path)
	}

	function startEditing(file: EditingFile) {
		editingFile.value = file
	}

	function stopEditing() {
		editingFile.value = null
	}

	const createMutation = useMutation({
		networkMode: 'always' as const,
		mutationFn: ({ path, type }: { path: string; type: 'file' | 'directory' }) =>
			type === 'directory'
				? createSshDirectory(toValue(serverId), path)
				: createSshFile(toValue(serverId), path),
		onSettled: refresh,
	})

	const renameMutation = useMutation({
		networkMode: 'always' as const,
		mutationFn: ({ source, destination }: { source: string; destination: string }) =>
			renameSshFile(toValue(serverId), source, destination),
		onSettled: refresh,
	})

	/**
	 * Results are reported with notifications. A failure still rejects, so the files table keeps the
	 * row open for another try.
	 */
	async function createItem(name: string, type: 'file' | 'directory') {
		try {
			await createMutation.mutateAsync({ path: joinPath(currentPath.value, name), type })
		} catch (error) {
			notifyFailure(formatMessage(commonMessages.createFailedLabel), error)
			throw error
		}
		addNotification({
			title: formatMessage(
				type === 'directory' ? messages.folderCreatedTitle : messages.fileCreatedTitle,
			),
			text: formatMessage(messages.createdText, { name }),
			type: 'success',
		})
	}

	async function renameItem(path: string, newName: string) {
		try {
			await renameMutation.mutateAsync({
				source: path,
				destination: joinPath(parentPath(path), newName),
			})
		} catch (error) {
			notifyFailure(formatMessage(commonMessages.renameFailedLabel), error)
			throw error
		}
		addNotification({
			title: formatMessage(messages.renamedTitle),
			text: formatMessage(messages.renamedText, { from: baseName(path), to: newName }),
			type: 'success',
		})
	}

	function moveItem(source: string, destination: string) {
		return renameMutation
			.mutateAsync({ source, destination })
			.then(() => undefined)
			.catch((error) => notifyFailure(formatMessage(commonMessages.moveFailedLabel), error))
	}

	async function deleteItem(path: string, recursive: boolean) {
		try {
			await deleteSshFile(toValue(serverId), path, recursive, crypto.randomUUID(), () => undefined)
		} catch (error) {
			notifyFailure(formatMessage(commonMessages.deleteFailedLabel), error)
		} finally {
			void refresh()
		}
	}

	async function readFile(path: string) {
		try {
			const file = await queryClient.fetchQuery(
				sshFileContentQueryOptions(toValue(serverId), normalizePath(path)),
			)
			if (file.lossy && !lossyPaths.has(path)) {
				lossyPaths.add(path)
				addNotification({
					title: formatMessage(messages.notUtf8Title),
					text: formatMessage(messages.notUtf8Text),
					type: 'warning',
				})
			}
			return file.content
		} catch (error) {
			throw toError(error)
		}
	}

	async function readFileAsBlob(path: string) {
		try {
			const bytes = await readSshBytes(toValue(serverId), normalizePath(path))
			const extension = path.split('.').pop()?.toLowerCase() ?? ''
			return new Blob([bytes], { type: IMAGE_TYPES[extension] })
		} catch (error) {
			throw toError(error)
		}
	}

	async function writeFile(path: string, content: string) {
		if (lossyPaths.has(path)) throw new Error(formatMessage(messages.notUtf8Text))
		try {
			await writeSshText(toValue(serverId), normalizePath(path), content)
		} catch (error) {
			throw toError(error)
		} finally {
			void refresh()
		}
	}

	function trackedServer() {
		return { id: toValue(serverId), name: toValue(serverName) }
	}

	async function runDownload(path: string, destination: string, name: string) {
		try {
			await runTracked(
				{ server: trackedServer(), label: formatMessage(messages.downloading, { name }) },
				(operationId, onProgress) =>
					downloadSshPath(
						toValue(serverId),
						normalizePath(path),
						destination,
						operationId,
						onProgress,
					),
			)
			addNotification({
				title: formatMessage(messages.downloadFinishedTitle),
				text: formatMessage(messages.downloadFinishedText, { path: destination }),
				type: 'success',
			})
		} catch (error) {
			notifyFailure(formatMessage(commonMessages.downloadFailedLabel), error)
		}
	}

	async function downloadFile(path: string, fileName: string) {
		const destination = await pickSavePath(fileName)
		if (destination) await runDownload(path, destination, fileName)
	}

	async function downloadFolder(path: string, folderName: string) {
		const [folder] = await pickLocalPaths('folder')
		if (!folder) return
		await runDownload(path, await joinLocalPath(folder, folderName), folderName)
	}

	function showUploadProgress(progress: SshTransferProgress) {
		const files = progress.files_total
		const completed = Math.min(progress.files_done, files)
		const fraction =
			progress.bytes_total > 0
				? (progress.bytes_done / progress.bytes_total) * files - completed
				: 0
		uploadState.value = {
			isUploading: true,
			currentFileName: progress.current_file ? baseName(progress.current_file) : null,
			currentFileProgress: Math.min(Math.max(fraction, 0), 1),
			uploadedBytes: progress.bytes_done,
			totalBytes: progress.bytes_total,
			completedFiles: completed,
			totalFiles: files,
		}
	}

	function notifyUploaded(count: number, name: string) {
		addNotification({
			title: formatMessage(messages.uploadFinishedTitle),
			text: formatMessage(messages.uploadFinishedText, { count, name }),
			type: 'success',
		})
	}

	async function uploadPaths(paths: string[]) {
		if (uploadState.value.isUploading || paths.length === 0) return
		uploadState.value = { ...IDLE_UPLOAD, isUploading: true }
		const name = baseName(paths[0])
		try {
			await runTracked(
				{
					server: trackedServer(),
					label: formatMessage(messages.uploading, { count: paths.length, name }),
				},
				(operationId, onProgress) => {
					uploadOperationId = operationId
					return uploadSshPaths(
						toValue(serverId),
						paths,
						currentPath.value,
						operationId,
						(progress) => {
							showUploadProgress(progress)
							onProgress(progress)
						},
					)
				},
			)
			notifyUploaded(paths.length, name)
		} catch (error) {
			notifyFailure(formatMessage(commonMessages.uploadFailedLabel), error)
		} finally {
			uploadOperationId = null
			uploadState.value = { ...IDLE_UPLOAD }
			void refresh()
		}
	}

	async function uploadFiles(files: File[]) {
		if (uploadState.value.isUploading || files.length === 0) return
		const directory = currentPath.value
		browserUploadCancelled = false
		const totalBytes = files.reduce((sum, file) => sum + file.size, 0)
		uploadState.value = {
			...IDLE_UPLOAD,
			isUploading: true,
			totalBytes,
			totalFiles: files.length,
		}
		const server = trackedServer()
		const task = trackServerOperation({
			id: crypto.randomUUID(),
			serverName: server.name,
			iconUrl: queryClient.getQueryData<string | null>(sshServerKeys.icon(server.id)),
			label: formatMessage(messages.uploading, { count: files.length, name: files[0].name }),
			onCancel: async () => {
				browserUploadCancelled = true
			},
		})
		let uploadedBytes = 0
		try {
			for (const file of files) {
				if (browserUploadCancelled) break
				task.update({
					bytes_done: uploadedBytes,
					bytes_total: totalBytes,
					files_done: uploadState.value.completedFiles,
					files_total: files.length,
					current_file: file.name,
				})
				const bytes = new Uint8Array(await file.arrayBuffer())
				await writeSshBytes(toValue(serverId), joinPath(directory, file.name), bytes)
				uploadedBytes += file.size
				uploadState.value.completedFiles++
			}
			if (browserUploadCancelled) {
				task.canceled()
			} else {
				task.succeed()
				notifyUploaded(files.length, files[0].name)
			}
		} catch (error) {
			task.fail(failureText(error))
			notifyFailure(formatMessage(commonMessages.uploadFailedLabel), error)
		} finally {
			uploadState.value = { ...IDLE_UPLOAD }
			void refresh()
		}
	}

	function cancelUpload() {
		browserUploadCancelled = true
		if (uploadOperationId) void cancelSshOperation(uploadOperationId).catch(() => undefined)
	}

	async function runExtraction(path: string, target: string, overwrite: boolean) {
		const name = baseName(path)
		try {
			await runTracked(
				{ server: trackedServer(), label: formatMessage(messages.extracting, { name }) },
				(operationId, onProgress) =>
					extractSshArchive(toValue(serverId), path, target, overwrite, operationId, onProgress),
			)
			addNotification({
				title: formatMessage(messages.extractFinishedTitle),
				text: formatMessage(messages.extractFinishedText, { name }),
				type: 'success',
			})
		} catch (error) {
			notifyFailure(formatMessage(commonMessages.extractFailedLabel), error)
		} finally {
			void refresh()
		}
	}

	/**
	 * Extracting reports conflicts first. The real extraction continues in the background while its
	 * progress is shown, so the layout's "extraction started" message is accurate.
	 */
	async function extractFile(
		path: string,
		override: boolean,
		dry: boolean,
	): Promise<ExtractDryRunResult | void> {
		const target = normalizePath(path.replace(/\.zip$/i, ''))
		if (!dry) {
			void runExtraction(normalizePath(path), target, override)
			return
		}
		try {
			const report = await dryRunSshExtract(toValue(serverId), normalizePath(path), target)
			return { modpack_name: null, conflicting_files: report.conflicting_files }
		} catch (error) {
			throw toError(error)
		}
	}

	function prefetchDirectory(path: string) {
		void queryClient.prefetchQuery(sshDirectoryQueryOptions(toValue(serverId), normalizePath(path)))
	}

	function prefetchFile(path: string) {
		void queryClient.prefetchQuery(
			sshFileContentQueryOptions(toValue(serverId), normalizePath(path)),
		)
	}

	const context: FileManagerContext = {
		items,
		loading: directoryQuery.isLoading,
		error: computed(() => (directoryQuery.error.value as Error | null) ?? null),
		currentPath,
		navigateTo,
		editingFile,
		startEditing,
		stopEditing,
		inlineNameEditing: true,
		plainConfirmations: true,
		hideFolderItemCount: true,
		createItem,
		renameItem,
		moveItem,
		deleteItem,
		readFile,
		readFileAsBlob,
		writeFile,
		downloadFile,
		downloadFolder,
		uploadFiles,
		uploadPaths,
		pickUploadPaths: pickLocalPaths,
		cancelUpload,
		uploadState,
		refresh: () => void refresh(),
		extractFile,
		prefetchDirectory,
		prefetchFile,
		basePath: computed(() => toValue(remoteRoot)),
	}

	return {
		context,
		directoryQuery,
		refresh,
	}
}
