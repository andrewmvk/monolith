import type { BrowseInstallContentType } from '@modrinth/ui'

import { useAppEvent } from '@/composables/use-app-event'
import { install_project_with_dependencies } from '@/helpers/instance'

/**
 * Installs CurseForge content into instances. The install runs in the background of the app: the
 * request resolves once the files are chosen, and the app reports how it ended with an instance
 * event, which is what this waits for.
 */
export function useCurseForgeInstance() {
	const waiters = new Map<string, (succeeded: boolean) => void>()

	function key(instanceId: string, projectId: string) {
		return `${instanceId}\0${projectId}`
	}

	function settle(instanceId: string, projectIds: string[], succeeded: boolean) {
		const first = projectIds[0]
		if (!first) return
		const resolve = waiters.get(key(instanceId, first))
		if (!resolve) return
		waiters.delete(key(instanceId, first))
		resolve(succeeded)
	}

	useAppEvent('instance', (event) => {
		if (event.event === 'content_install_finished') {
			settle(event.instance_id, event.project_ids, true)
		} else if (event.event === 'content_install_failed') {
			settle(event.instance_id, event.project_ids, false)
		}
	})

	/**
	 * Installs a project and what it requires into an instance. Resolves with whether it worked; the
	 * reason a background install failed is already shown by the app. Throws when no files could be
	 * chosen.
	 */
	async function installIntoInstance(
		instanceId: string,
		projectId: string,
		versionId: string | null,
		contentType: BrowseInstallContentType,
		selected: { game_versions?: string[]; loaders?: string[] } = {},
	): Promise<boolean> {
		const waiterKey = key(instanceId, projectId)
		waiters.get(waiterKey)?.(false)
		let resolver: (succeeded: boolean) => void = () => {}
		const result = new Promise<boolean>((resolve) => {
			resolver = resolve
		})
		waiters.set(waiterKey, resolver)
		try {
			await install_project_with_dependencies(instanceId, {
				project_id: projectId,
				version_id: versionId,
				content_type: contentType,
				selected,
			})
		} catch (error) {
			waiters.delete(waiterKey)
			throw error
		}
		return await result
	}

	return { installIntoInstance }
}
