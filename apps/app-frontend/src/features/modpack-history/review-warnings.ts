import { defineMessages } from '@modrinth/ui'

import type { PreviewWarning } from '@/platform/app-lib/modpack-history/types'

import type { FormatMessage } from './change-messages'

interface ReviewWarning {
	key: PreviewWarning['code']
	type: 'warning' | 'info'
	text: string
}

const messages = defineMessages({
	uncheckedAdded: {
		id: 'modpack-history.review.warning.unchecked-added',
		defaultMessage:
			'{count, plural, one {# mod you added was} other {# mods you added were}} not checked against the new version.',
	},
	manualDownloads: {
		id: 'modpack-history.review.warning.manual-downloads',
		defaultMessage:
			'{count, plural, one {# file of this modpack can} other {# files of this modpack can}} only be downloaded from CurseForge. Add {count, plural, one {it} other {them}} by hand.',
	},
	serverOnline: {
		id: 'modpack-history.review.warning.server-online',
		defaultMessage: 'The server is running. Restart it after the update to use the new content.',
	},
	baselineRebuilt: {
		id: 'modpack-history.review.warning.baseline-rebuilt',
		defaultMessage:
			'Monolith rebuilt the original modpack from its download, so everything that differs from it counts as your change.',
	},
})

export function describeWarning(warning: PreviewWarning, format: FormatMessage): ReviewWarning {
	const key = warning.code
	switch (warning.code) {
		case 'unchecked_added':
			return {
				key,
				type: 'info',
				text: format(messages.uncheckedAdded, { count: warning.count }),
			}
		case 'manual_downloads':
			return {
				key,
				type: 'warning',
				text: format(messages.manualDownloads, { count: warning.count }),
			}
		case 'server_online':
			return { key, type: 'warning', text: format(messages.serverOnline) }
		case 'baseline_rebuilt':
			return { key, type: 'info', text: format(messages.baselineRebuilt) }
	}
}
