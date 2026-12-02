import { invoke } from '@tauri-apps/api/core'

import type { MinecraftCredentials } from './types'

/** Creates or reuses the offline account for `name` and makes it active. */
export function offlineLogin(name: string): Promise<MinecraftCredentials> {
	return invoke('plugin:auth|offline_login', { name })
}
