import type { Kyros } from '@modrinth/api-client'
import type { ComputedRef, Ref } from 'vue'

import { createContext } from '#ui/providers/create-context'

import type {
	EditingFile,
	ExtractDryRunResult,
	FileItem,
	FileOperation,
	UploadState,
} from '../types'

export interface FileManagerContext {
	items: Ref<FileItem[]>
	loading: Ref<boolean>
	error: Ref<Error | null>

	currentPath: Ref<string>
	navigateTo: (path: string) => void

	editingFile: Ref<EditingFile | null>
	startEditing: (file: EditingFile) => void
	stopEditing: () => void

	/**
	 * With `inlineNameEditing`, a rejected promise keeps the row open so the name can be corrected,
	 * and the implementation reports the failure itself, for example with a notification.
	 */
	createItem: (name: string, type: 'file' | 'directory') => Promise<void>
	renameItem: (path: string, newName: string) => Promise<void>
	/**
	 * Creates and renames by typing the name in the files table, in a new first row or in the name
	 * cell, instead of in a modal. Names are only checked for what no file system accepts.
	 */
	inlineNameEditing?: boolean
	/** Confirms deletions with the default destructive confirmation, without a warning box. */
	plainConfirmations?: boolean
	/** Leaves the size of folders empty, for file systems that do not report an item count. */
	hideFolderItemCount?: boolean
	moveItem: (source: string, destination: string) => Promise<void>
	deleteItem: (path: string, recursive: boolean) => Promise<void>

	readFile: (path: string) => Promise<string>
	readFileAsBlob: (path: string) => Promise<Blob>
	writeFile: (path: string, content: string) => Promise<void>
	downloadFile: (path: string, fileName: string) => Promise<void>
	/** Downloads a whole folder. Folders get a download action only when this is provided. */
	downloadFolder?: (path: string, folderName: string) => Promise<void>
	statFile?: (path: string) => Promise<Kyros.Files.v1.FileStatResponse>
	zipFolder?: (path: string) => Promise<void>
	zipPaths?: (parent: string, include: string[], target: string) => Promise<void>

	uploadFiles: (files: File[]) => void
	/**
	 * Uploads local files and folders by their native path, so nothing is read into the webview.
	 * Native drops and the pickers below use it instead of `uploadFiles` when it is provided.
	 */
	uploadPaths?: (paths: string[]) => void
	/** Asks the user for local files or a folder to upload. Resolves to no paths when cancelled. */
	pickUploadPaths?: (kind: 'files' | 'folder') => Promise<string[]>
	cancelUpload?: () => void
	uploadState?: Ref<UploadState> | ComputedRef<UploadState>

	refresh: () => void

	isBusy?: Ref<boolean> | ComputedRef<boolean>
	busyTooltip?: Ref<string | undefined> | ComputedRef<string | undefined>
	busyWarning?: Ref<string | null> | ComputedRef<string | null>
	isReadOnly?: (path: string) => boolean
	readOnlyReason?: Ref<string> | ComputedRef<string>

	extractFile?: (
		path: string,
		override: boolean,
		dry: boolean,
	) => Promise<ExtractDryRunResult | void>
	activeOperations?: Ref<FileOperation[]> | ComputedRef<FileOperation[]>
	dismissOperation?: (id: string, action: 'dismiss' | 'cancel') => void

	prefetchDirectory?: (path: string) => void
	prefetchFile?: (path: string) => void

	showInstallFromUrl?: boolean
	basePath?: Ref<string> | ComputedRef<string>
	openInFolder?: (path: string) => void

	downloadButtonLabel?: string
	uploadingLabel?: (completed: number, total: number) => string

	canRestart?: boolean
	restartServer?: () => Promise<void>
	canShareToMclogs?: boolean
	shareToMclogs?: (content: string) => Promise<void>
}

export const [injectFileManager, provideFileManager] = createContext<FileManagerContext>(
	'FilePageLayout',
	'fileManagerContext',
)
