import { createContext } from '@modrinth/ui'

interface SshServerSettingsContext {
	closeModal: () => void
}

export const [injectSshServerSettings, provideSshServerSettings] =
	createContext<SshServerSettingsContext>('SshServerSettingsModal', 'sshServerSettings')
