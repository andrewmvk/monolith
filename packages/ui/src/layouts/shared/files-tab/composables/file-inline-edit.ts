import type { Ref } from 'vue'
import { computed, ref, shallowRef } from 'vue'

import { useVIntl } from '#ui/composables/i18n'

import { fileValidationMessages } from '../components/modals/file-validation-messages'
import type { FileItem } from '../types'

const MAX_NAME_BYTES = 255

function hasControlCharacter(name: string) {
	return [...name].some((char) => {
		const code = char.charCodeAt(0)
		return code < 32 || code === 127
	})
}

export type InlineEdit =
	| { mode: 'create'; type: 'file' | 'directory'; revision: number }
	| { mode: 'rename'; item: FileItem; revision: number }

interface InlineEditOptions {
	items: Ref<FileItem[]>
	createItem: (name: string, type: 'file' | 'directory') => Promise<void>
	renameItem: (item: FileItem, newName: string) => Promise<void>
}

/**
 * State of the single inline name editor of the files table: a new file or folder in a first row,
 * or the name cell of a row being renamed. Names that cannot work are rejected on the row without
 * asking the implementation. When the action itself fails, the row stays open so the user can try
 * again, and the implementation is the one to tell them why.
 */
export function useFileInlineEdit({ items, createItem, renameItem }: InlineEditOptions) {
	const { formatMessage } = useVIntl()

	const edit = shallowRef<InlineEdit | null>(null)
	const error = ref<string>()
	const pending = ref(false)
	let revision = 0

	const creating = computed(() => (edit.value?.mode === 'create' ? edit.value : null))
	const renamingPath = computed(() => (edit.value?.mode === 'rename' ? edit.value.item.path : null))

	function startCreate(type: 'file' | 'directory') {
		if (pending.value) return
		error.value = undefined
		edit.value = { mode: 'create', type, revision: ++revision }
	}

	function startRename(item: FileItem) {
		if (pending.value) return
		error.value = undefined
		edit.value = { mode: 'rename', item, revision: ++revision }
	}

	function cancel() {
		if (pending.value) return
		edit.value = null
		error.value = undefined
	}

	function clearError() {
		error.value = undefined
	}

	function validate(name: string, current: InlineEdit): string | undefined {
		if (!name) return formatMessage(fileValidationMessages.nameRequired)
		if (name.includes('/')) return formatMessage(fileValidationMessages.nameHasSlash)
		if (name === '.' || name === '..') return formatMessage(fileValidationMessages.nameReserved)
		if (hasControlCharacter(name) || new TextEncoder().encode(name).length > MAX_NAME_BYTES) {
			return formatMessage(fileValidationMessages.nameInvalid)
		}
		const ownPath = current.mode === 'rename' ? current.item.path : null
		if (items.value.some((item) => item.name === name && item.path !== ownPath)) {
			return formatMessage(fileValidationMessages.nameExists, { name })
		}
		return undefined
	}

	async function submit(rawName: string) {
		const current = edit.value
		if (!current || pending.value) return

		const name = rawName.trim()
		if (current.mode === 'rename' && name === current.item.name) {
			cancel()
			return
		}

		const problem = validate(name, current)
		if (problem) {
			error.value = problem
			return
		}

		pending.value = true
		try {
			if (current.mode === 'create') await createItem(name, current.type)
			else await renameItem(current.item, name)
			edit.value = null
			error.value = undefined
		} catch {
			// The row stays open for another try; the implementation reports why it failed.
		} finally {
			pending.value = false
		}
	}

	return {
		edit,
		creating,
		renamingPath,
		error,
		pending,
		startCreate,
		startRename,
		cancel,
		clearError,
		submit,
	}
}
