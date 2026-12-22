export type SshFileKind = 'file' | 'directory' | 'symlink'

/** One item of a remote folder. Paths are POSIX paths relative to the server's remote root. */
export interface SshFileEntry {
	name: string
	path: string
	type: SshFileKind
	size: number | null
	modified: number
	created: number
	/** The Unix permission bits, when the server reports them. */
	permissions: number | null
	/** Where a symlink points. */
	target: string | null
}

/** A file read for the editor. `lossy` means invalid UTF-8 was replaced while decoding. */
export interface SshTextFile {
	content: string
	lossy: boolean
	size: number
}

/**
 * How far a transfer is. `unit` says what the counters count: with `files`, the phase counts the
 * files it handles, and `bytes_done` and `bytes_total` hold the same file counts as
 * `files_done` and `files_total` so that a bar can still be drawn from them.
 */
export type SshProgressPhase = 'recording_content' | 'recording_pack_files'

export interface SshTransferProgress {
	unit: 'bytes' | 'files'
	bytes_done: number
	bytes_total: number
	files_done: number
	files_total: number
	current_file: string | null
	/** The step the operation is in when it moves no bytes, which is shown instead of a file. */
	phase: SshProgressPhase | null
}

export interface SshTransferSummary {
	files: number
	bytes: number
}

export interface SshExtractReport {
	/** Archive entries that already exist in the target, as paths relative to the remote root. */
	conflicting_files: string[]
	files: number
	bytes: number
}
