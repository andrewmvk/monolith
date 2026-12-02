import { invoke } from '@tauri-apps/api/core'

import { progressChannel } from '../progress-channel'
import type { SshTransferProgress } from '../ssh-files/types'
import type { SshServer } from '../ssh-servers/types'
import type {
	SshDetectedInstallation,
	SshInstallationChange,
	SshInstallReport,
	SshPlatformSupport,
} from './types'

/** Which loaders can be installed on a server, and why the others cannot. */
export function listSshInstallPlatforms(): Promise<SshPlatformSupport[]> {
	return invoke('plugin:ssh-install|ssh_install_platforms')
}

/** Suggests the loader and Minecraft version a server runs. Nothing is saved. */
export function detectSshInstallation(serverId: string): Promise<SshDetectedInstallation> {
	return invoke('plugin:ssh-install|ssh_install_detect', { serverId })
}

/** Records the loader and versions of a server without changing anything on it. */
export function setSshInstallation(
	serverId: string,
	change: SshInstallationChange,
): Promise<SshServer> {
	return invoke('plugin:ssh-install|ssh_install_set_installation', { serverId, change })
}

/** Downloads the server jar of a loader and version, puts it on the server and records it. */
export function installSshServer(
	serverId: string,
	change: SshInstallationChange,
	operationId: string,
	onProgress: (progress: SshTransferProgress) => void,
): Promise<SshInstallReport> {
	return invoke('plugin:ssh-install|ssh_install_server', {
		serverId,
		change,
		operationId,
		onProgress: progressChannel(onProgress),
	})
}
