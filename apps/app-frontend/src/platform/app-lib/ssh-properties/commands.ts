import { invoke } from '@tauri-apps/api/core'

import type { SshPropertiesPatch, SshServerProperties } from './types'

export function getSshProperties(serverId: string): Promise<SshServerProperties> {
	return invoke('plugin:ssh-properties|ssh_properties_get', { serverId })
}

/** Changes only the given properties and resolves to the properties afterwards. */
export function patchSshProperties(
	serverId: string,
	patch: SshPropertiesPatch,
): Promise<SshServerProperties> {
	return invoke('plugin:ssh-properties|ssh_properties_patch', { serverId, patch })
}
