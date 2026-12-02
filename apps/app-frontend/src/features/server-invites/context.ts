import { createContext } from '@modrinth/ui'
import type { Ref } from 'vue'

export interface ServerInvites {
	/**
	 * Opens a file as an invite when it is one, and resolves to whether it was. A plain modpack is
	 * left to the caller.
	 */
	handleFile: (path: string) => Promise<boolean>
	/** Asks for an invite file and opens it. */
	pickAndJoin: () => Promise<void>
	/**
	 * Looks for an update before an instance of an invite is played. Resolves to whether the caller
	 * may launch now. When it does not, the update was offered and `launch` runs from the choices
	 * of the update modal. Instances that did not come from an invite resolve to true at once.
	 */
	beforePlay: (instanceId: string, launch: LaunchAction) => Promise<boolean>
	checkForUpdate: (instanceId: string) => Promise<void>
	isChecking: (instanceId: string) => boolean
	/** Runs `launch` once the update check of `beforePlay` allows it. */
	playInstance: (instanceId: string, launch: LaunchAction) => Promise<void>
	/** Plays the owner's own copy of a server, which is made or brought up to date first. */
	playOwnServer: (server: { id: string; name: string }) => Promise<void>
}

/** Starts the game for an instance. What it returns is not used. */
export type LaunchAction = () => Promise<void>

export const [injectServerInvites, provideServerInvites] = createContext<ServerInvites>(
	'root',
	'serverInvites',
)

/**
 * The invite actions of the handler component once it has mounted. Until then, files are not
 * invites and playing launches directly, with launch errors going to `onLaunchError`.
 */
export function createServerInvites(
	handler: Ref<{ invites: ServerInvites } | undefined>,
	onLaunchError: (error: unknown) => void,
) {
	const invites = () => handler.value?.invites
	return {
		handleFile: async (path) => (await invites()?.handleFile(path)) ?? false,
		pickAndJoin: async () => invites()?.pickAndJoin(),
		beforePlay: async (instanceId, launch) =>
			(await invites()?.beforePlay(instanceId, launch)) ?? true,
		checkForUpdate: async (instanceId) => invites()?.checkForUpdate(instanceId),
		isChecking: (instanceId) => invites()?.isChecking(instanceId) ?? false,
		playInstance: async (instanceId, launch) => {
			const current = invites()
			if (current) await current.playInstance(instanceId, launch)
			else await launch().catch(onLaunchError)
		},
		playOwnServer: async (server) => invites()?.playOwnServer(server),
	} satisfies ServerInvites
}
