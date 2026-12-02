import { onScopeDispose } from 'vue'

import type { SshContentItem } from '@/platform/app-lib/ssh-content/types'

interface EmbeddedIcon {
	source: string
	url: string
}

function dataUrlToBlob(dataUrl: string): Blob {
	const comma = dataUrl.indexOf(',')
	const mimeEnd = dataUrl.indexOf(';')
	const binary = atob(dataUrl.slice(comma + 1))
	const bytes = new Uint8Array(binary.length)
	for (let index = 0; index < binary.length; index += 1) {
		bytes[index] = binary.charCodeAt(index)
	}
	return new Blob([bytes], { type: dataUrl.slice('data:'.length, mimeEnd) })
}

/**
 * Short object URLs for the icons that files carry, which the server list gives as base64 data
 * URLs of up to 128 KiB. A row that scrolls into view would otherwise hand the whole string to its
 * image again every time. The URL of an icon is made once, when its row is first mapped, and kept
 * until the item or its icon is gone.
 */
export function useEmbeddedIconUrls() {
	const icons = new Map<string, EmbeddedIcon>()

	function urlOf(item: SshContentItem): string | undefined {
		const source = item.embedded_icon
		if (!source) return undefined
		const known = icons.get(item.path)
		if (known?.source === source) return known.url
		if (known) URL.revokeObjectURL(known.url)
		const url = URL.createObjectURL(dataUrlToBlob(source))
		icons.set(item.path, { source, url })
		return url
	}

	/** Frees the URLs of items that are no longer in the list. */
	function keepOnly(paths: ReadonlySet<string>) {
		for (const [path, icon] of icons) {
			if (paths.has(path)) continue
			URL.revokeObjectURL(icon.url)
			icons.delete(path)
		}
	}

	onScopeDispose(() => {
		for (const icon of icons.values()) URL.revokeObjectURL(icon.url)
		icons.clear()
	})

	return { urlOf, keepOnly }
}
