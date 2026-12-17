import { createContext } from '@modrinth/ui'
import type { ComputedRef } from 'vue'

import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

interface SshServerPageContext {
	/** The saved server the page is about, once it has loaded. */
	server: ComputedRef<SshServer | undefined>
	/** Opens the server settings, optionally on a tab. */
	openSettings: (tab?: 'general' | 'installation' | 'properties' | 'advanced') => void
}

export const [injectSshServerPage, provideSshServerPage] = createContext<SshServerPageContext>(
	'SshServerPage',
	'sshServerPage',
)
