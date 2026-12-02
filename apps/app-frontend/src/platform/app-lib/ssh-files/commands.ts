import { invoke } from '@tauri-apps/api/core'

import { progressChannel } from '../progress-channel'
import type {
	SshExtractReport,
	SshFileEntry,
	SshTextFile,
	SshTransferProgress,
	SshTransferSummary,
} from './types'

export function listSshFiles(serverId: string, path: string): Promise<SshFileEntry[]> {
	return invoke('plugin:ssh-files|ssh_file_list', { serverId, path })
}

export function createSshFile(serverId: string, path: string): Promise<void> {
	return invoke('plugin:ssh-files|ssh_file_create', { serverId, path })
}

export function createSshDirectory(serverId: string, path: string): Promise<void> {
	return invoke('plugin:ssh-files|ssh_file_create_directory', { serverId, path })
}

/** Renames or moves an item. An existing destination is never replaced. */
export function renameSshFile(
	serverId: string,
	source: string,
	destination: string,
): Promise<void> {
	return invoke('plugin:ssh-files|ssh_file_rename', { serverId, source, destination })
}

/** Deletes an item and resolves to how many items were removed. */
export function deleteSshFile(
	serverId: string,
	path: string,
	recursive: boolean,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<number> {
	return invoke('plugin:ssh-files|ssh_file_delete', {
		serverId,
		path,
		recursive,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

export function readSshText(serverId: string, path: string): Promise<SshTextFile> {
	return invoke('plugin:ssh-files|ssh_file_read_text', { serverId, path })
}

export function readSshBytes(serverId: string, path: string): Promise<ArrayBuffer> {
	return invoke('plugin:ssh-files|ssh_file_read_bytes', { serverId, path })
}

export function writeSshText(serverId: string, path: string, content: string): Promise<void> {
	return invoke('plugin:ssh-files|ssh_file_write_text', { serverId, path, content })
}

/** Replaces a file with raw bytes, which travel as the request body instead of JSON. */
export function writeSshBytes(serverId: string, path: string, bytes: Uint8Array): Promise<void> {
	return invoke('plugin:ssh-files|ssh_file_write_bytes', bytes, {
		headers: {
			'x-server-id': encodeURIComponent(serverId),
			'x-path': encodeURIComponent(path),
		},
	})
}

/** Uploads local files and folders by path into a remote folder. */
export function uploadSshPaths(
	serverId: string,
	sources: string[],
	directory: string,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshTransferSummary> {
	return invoke('plugin:ssh-files|ssh_file_upload', {
		serverId,
		sources,
		directory,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

/** Downloads a remote file to a local file path, or a remote folder into a local folder. */
export function downloadSshPath(
	serverId: string,
	path: string,
	destination: string,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshTransferSummary> {
	return invoke('plugin:ssh-files|ssh_file_download', {
		serverId,
		path,
		destination,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

export function dryRunSshExtract(
	serverId: string,
	path: string,
	target: string,
): Promise<SshExtractReport> {
	return invoke('plugin:ssh-files|ssh_file_extract_dry_run', { serverId, path, target })
}

export function extractSshArchive(
	serverId: string,
	path: string,
	target: string,
	overwrite: boolean,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshExtractReport> {
	return invoke('plugin:ssh-files|ssh_file_extract', {
		serverId,
		path,
		target,
		overwrite,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}

export function cancelSshOperation(operationId: string): Promise<void> {
	return invoke('plugin:ssh-files|ssh_file_cancel', { operationId })
}
