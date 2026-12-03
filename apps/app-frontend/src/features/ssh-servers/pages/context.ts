import { createContext } from '@modrinth/ui'
import type { ComputedRef, Ref } from 'vue'

import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

interface SshServerPageContext {
	/** The saved server the page is about, once it has loaded. */
	server: ComputedRef<SshServer | undefined>
	/** Opens the server settings, optionally on a tab. */
	openSettings: (tab?: 'general' | 'installation' | 'properties' | 'advanced') => void
	/** Looks at the server's files for its loader and versions and offers what it finds. */
	detectInstallation: () => Promise<void>
	detectingInstallation: Ref<boolean>
}

export const [injectSshServerPage, provideSshServerPage] = createContext<SshServerPageContext>(
	'SshServerPage',
	'sshServerPage',
)
