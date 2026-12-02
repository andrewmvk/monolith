import { createContext } from './create-context'

export interface AppBackupContext {
	createBackup: () => Promise<void>
	/** The backup is of a server, not an instance, which only changes how the warning is worded. */
	isServer?: boolean
}

export const [injectAppBackup, provideAppBackup] = createContext<AppBackupContext>(
	'AppBackupContext',
	'appBackupContext',
)
