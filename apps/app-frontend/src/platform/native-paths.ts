import { join } from '@tauri-apps/api/path'
import { open, save } from '@tauri-apps/plugin-dialog'

function toPaths(selection: string | string[] | null): string[] {
	if (selection === null) return []
	return Array.isArray(selection) ? selection : [selection]
}

/**
 * Asks for local files or a local folder. Resolves to no paths when the dialog is cancelled.
 * `extensions` limits the files the dialog offers, without the dot. `title` and `defaultPath` set
 * the dialog's title and where it opens.
 */
export async function pickLocalPaths(
	kind: 'files' | 'folder',
	extensions?: string[],
	options: { title?: string; defaultPath?: string } = {},
): Promise<string[]> {
	return toPaths(
		await open({
			multiple: kind === 'files',
			directory: kind === 'folder',
			filters: extensions ? [{ name: extensions.join(', '), extensions }] : undefined,
			...options,
		}),
	)
}

/** Asks where to save a file. Resolves to `null` when the dialog is cancelled. */
export function pickSavePath(defaultName: string): Promise<string | null> {
	return save({ defaultPath: defaultName })
}

/** Joins local path segments with the separator of this computer. */
export function joinLocalPath(...segments: string[]): Promise<string> {
	return join(...segments)
}
