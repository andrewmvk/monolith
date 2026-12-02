import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useRouter } from 'vue-router'

import { install_create_modpack_instance, installJobInstanceId } from '@/helpers/install'
import { prepareCurseForgeModpack } from '@/platform/app-lib/curseforge/commands'

const messages = defineMessages({
	manualDownloadsTitle: {
		id: 'app.curseforge.modpack.manual-downloads-title',
		defaultMessage: 'Some files need a manual download',
	},
	manualDownloadsText: {
		id: 'app.curseforge.modpack.manual-downloads-text',
		defaultMessage:
			'The authors of these files only allow downloading them from CurseForge, so they were left out: {files}',
	},
})

/**
 * Installing a CurseForge modpack as an instance. The pack and the files it lists are downloaded
 * and checked first, and the instance is then created from the pack the way a pack file on this
 * computer is.
 */
export function useCurseForgeModpackInstance() {
	const router = useRouter()
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()

	/** Resolves to the id of the new instance, or null when it could not be started. */
	async function installAsInstance(projectId: string, versionId: string): Promise<string | null> {
		const prepared = await prepareCurseForgeModpack(projectId, versionId)
		if (prepared.manual_downloads.length > 0) {
			addNotification({
				type: 'warning',
				title: formatMessage(messages.manualDownloadsTitle),
				text: formatMessage(messages.manualDownloadsText, {
					files: prepared.manual_downloads.map((file) => `${file.name} (${file.url})`).join(', '),
				}),
			})
		}
		const job = await install_create_modpack_instance(
			{ type: 'fromFile', path: prepared.path },
			{ name: prepared.name },
		)
		const instanceId = installJobInstanceId(job)
		if (instanceId) await router.push(`/instance/${encodeURIComponent(instanceId)}`)
		return instanceId
	}

	return { installAsInstance }
}
