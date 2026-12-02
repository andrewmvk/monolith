import { Channel } from '@tauri-apps/api/core'

import type { SshTransferProgress } from './ssh-files/types'

/** The channel a command reports its transfer progress on. */
export function progressChannel(onProgress: (progress: SshTransferProgress) => void) {
	return new Channel<SshTransferProgress>(onProgress)
}
