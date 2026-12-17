import type { Archon } from '@modrinth/api-client'
import type { QueryKey } from '@tanstack/vue-query'
import { computed, type ComputedRef, type Ref } from 'vue'

import { useServerPermissions } from '#ui/composables/server-permissions'
import { injectModrinthClient, injectModrinthServerContext } from '#ui/providers'
import { createContext } from '#ui/providers/create-context'

/**
 * Where the shared properties page loads and saves `server.properties`, and what it may offer
 * around that. Modrinth Hosting is the default and needs no provider. Another kind of server
 * provides its own source above the page.
 */
export interface ServerPropertiesSource {
	/** Names the server for the save banner's restart action. */
	serverId: string
	/** Identifies the loaded properties in the query cache. */
	queryKey: ComputedRef<QueryKey>
	enabled: ComputedRef<boolean>
	load: () => Promise<Archon.Content.v1.PropertiesFields>
	save: (patch: Archon.Content.v1.PatchPropertiesFields) => Promise<void>
	canEdit: ComputedRef<boolean>
	editDeniedMessage: ComputedRef<string | undefined>
	/** Whether the save banner offers to restart the server too. */
	canRestart: ComputedRef<boolean>
	/** Restarts the server for the save banner, in place of the Modrinth Hosting power action. */
	restart?: () => void | Promise<void>
	/** Whether the server is busy, which blocks saving. */
	busy: ComputedRef<boolean>
	/** The properties are loaded again whenever this counter changes. */
	reloadTrigger?: Ref<number>
	/** Where the full file can be edited. */
	filesTabLink: ComputedRef<string>
	/** Whether the MOTD is checked against the hosting usage guidelines. */
	checksMotd: boolean
	/** Shows the warning about missing properties below the properties instead of above them. */
	missingPropertiesBelow?: boolean
	/** Replaces the text of the notification shown after the properties are saved. */
	saveSuccessText?: string
	/** Lists every property of the file, with a field type that fits it, not only the usual ones. */
	showAllProperties?: boolean
}

export const [injectServerPropertiesSource, provideServerPropertiesSource] =
	createContext<ServerPropertiesSource>('ServerSettings', 'serverPropertiesSource')

function useHostingPropertiesSource(): ServerPropertiesSource {
	const client = injectModrinthClient()
	const { serverId, worldId, powerState, busyReasons } = injectModrinthServerContext()
	const { canUseAdvancedSettings, canUsePowerActions, permissionDeniedMessage } =
		useServerPermissions()

	return {
		serverId,
		queryKey: computed(() => ['servers', 'properties', 'v1', serverId, worldId.value]),
		enabled: computed(() => worldId.value !== null),
		load: () => client.archon.properties_v1.getProperties(serverId, worldId.value!),
		save: (patch) => client.archon.properties_v1.patchProperties(serverId, worldId.value!, patch),
		canEdit: canUseAdvancedSettings,
		editDeniedMessage: computed(() =>
			canUseAdvancedSettings.value ? undefined : permissionDeniedMessage.value,
		),
		canRestart: canUsePowerActions,
		busy: computed(() => busyReasons.value.length > 0),
		reloadTrigger: powerState,
		filesTabLink: computed(
			() =>
				`/hosting/manage/${encodeURIComponent(serverId)}/files?path=/&editing=server.properties`,
		),
		checksMotd: true,
	}
}

/** The provided source, or the one for Modrinth Hosting when none is provided. */
export function useServerPropertiesSource(): ServerPropertiesSource {
	return injectServerPropertiesSource(null) ?? useHostingPropertiesSource()
}
