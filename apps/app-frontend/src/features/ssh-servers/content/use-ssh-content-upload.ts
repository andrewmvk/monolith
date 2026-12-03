import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { type ComputedRef, type MaybeRefOrGetter, toValue } from 'vue'

import { is_file_on_modrinth } from '@/helpers/instance'
import { addSshContentFiles } from '@/platform/app-lib/ssh-content/commands'
import type { SshContentKind } from '@/platform/app-lib/ssh-content/types'
import { pickLocalPaths } from '@/platform/native-paths'
import { useUnknownFileWarning } from '@/shared/composables/use-unknown-file-warning'

import { useSshFailureNotifier } from '../error-messages'
import { nameFromFile } from './content-relations'

const messages = defineMessages({
	failedToUpload: {
		id: 'app.ssh-servers.content.failed-to-upload',
		defaultMessage: 'Failed to upload file',
	},
	uploadedTitle: {
		id: 'app.ssh-servers.content.uploaded-title',
		defaultMessage: 'Successfully uploaded',
	},
	uploadedOne: {
		id: 'app.ssh-servers.content.uploaded-one',
		defaultMessage: '"{name}" was added',
	},
	uploadedMany: {
		id: 'app.ssh-servers.content.uploaded-many',
		defaultMessage: '{count} projects were added',
	},
})

/**
 * Adding files from this computer to a self-hosted server. Files that Modrinth does not know ask
 * first, since nothing says what they are. The kind of each file follows its extension and what
 * the server's loader reads.
 */
export function useSshContentUpload(options: {
	serverId: MaybeRefOrGetter<string>
	/** The kind of content the server's loader reads. */
	type: ComputedRef<SshContentKind>
	runOperation: <T>(run: (operationId: string) => Promise<T>) => Promise<T>
	reload: () => Promise<void>
}) {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const notifyFailure = useSshFailureNotifier()
	const unknownFile = useUnknownFileWarning()

	/**
	 * The kind of content a local file is: data packs are zip files, and jars are what the server's
	 * loader reads, mods or plugins. A server without a loader reads no jars.
	 */
	function kindOfFile(path: string): SshContentKind | null {
		if (path.toLowerCase().endsWith('.zip')) return 'datapack'
		return options.type.value === 'datapack' ? null : options.type.value
	}

	async function uploadFiles() {
		const extensions = options.type.value === 'datapack' ? ['zip'] : ['jar', 'zip']
		const paths = await pickLocalPaths('files', extensions)
		if (paths.length === 0) return

		const recognized = await Promise.all(
			paths.map((path) => is_file_on_modrinth(path).catch(() => true)),
		)
		const confirmed = new Map<SshContentKind, string[]>()
		for (const [index, path] of paths.entries()) {
			const kind = kindOfFile(path)
			if (!kind) continue
			const fileName = path.split(/[\\/]/).pop() ?? path
			if (recognized[index] || (await unknownFile.confirmInstallation(fileName))) {
				confirmed.set(kind, [...(confirmed.get(kind) ?? []), path])
			}
		}
		if (confirmed.size === 0) return

		try {
			const added: string[] = []
			for (const [kind, files] of confirmed) {
				added.push(
					...(await options.runOperation((operationId) =>
						addSshContentFiles(
							toValue(options.serverId),
							kind,
							files,
							operationId,
							() => undefined,
						),
					)),
				)
			}
			const names = added.map((path) => nameFromFile(path.split('/').pop() ?? path))
			addNotification({
				type: 'success',
				title: formatMessage(messages.uploadedTitle),
				text:
					names.length === 1
						? formatMessage(messages.uploadedOne, { name: names[0] })
						: formatMessage(messages.uploadedMany, { count: names.length }),
			})
		} catch (failure) {
			notifyFailure(formatMessage(messages.failedToUpload), failure)
		} finally {
			void options.reload()
		}
	}

	return {
		uploadFiles: () => void uploadFiles(),
		unknownFileModal: unknownFile.modal,
		unknownFileName: unknownFile.fileName,
		cancelUnknownFile: unknownFile.cancel,
		continueUnknownFile: unknownFile.proceed,
	}
}
