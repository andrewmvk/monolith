import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'

import type { CurseForgeManualDownload } from '@/platform/app-lib/curseforge/types'

const messages = defineMessages({
	title: {
		id: 'app.manual-downloads.title',
		defaultMessage: 'Some files need a manual download',
	},
	text: {
		id: 'app.manual-downloads.text',
		defaultMessage:
			'The authors of these files only allow downloading them from CurseForge, so they were left out: {files}',
	},
})

/** Warns about the files of a CurseForge modpack that can only be downloaded by hand. */
export function useManualDownloadNotice() {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()

	return (files: CurseForgeManualDownload[]) => {
		if (files.length === 0) return
		addNotification({
			type: 'warning',
			title: formatMessage(messages.title),
			text: formatMessage(messages.text, {
				files: files.map((file) => `${file.name} (${file.url})`).join(', '),
			}),
		})
	}
}
