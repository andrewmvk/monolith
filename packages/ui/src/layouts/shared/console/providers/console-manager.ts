import type { Mclogs } from '@modrinth/api-client'
import type { Terminal } from '@xterm/xterm'
import type { ComputedRef, Ref } from 'vue'

import { createContext } from '#ui/providers/create-context'

import type { LogLine, LogSource } from '../types'

export interface ConsoleHostTerminal {
	active: Ref<boolean> | ComputedRef<boolean>
	attach: (terminal: Terminal) => void
	detach: () => void
	/** The last lines of the log, written above the host terminal when it opens. */
	loadHistory?: () => Promise<LogLine[]>
	onData: (data: string) => void
	onResize: (cols: number, rows: number) => void
}

export interface ConsoleLink {
	/** The text in the log that becomes clickable wherever it shows up. */
	text: string
	onActivate: () => void
}

export interface ConsoleManagerContext {
	logLines: Ref<LogLine[]>

	logSources?: ComputedRef<LogSource[]>
	activeLogSourceIndex?: Ref<number>

	sendCommand?: (cmd: string) => void
	showCommandInput?: boolean | Ref<boolean> | ComputedRef<boolean>
	disableCommandInput?: boolean | Ref<boolean> | ComputedRef<boolean>
	disableCommandInputTooltip?: string | Ref<string | undefined> | ComputedRef<string | undefined>

	loading?: Ref<boolean> | ComputedRef<boolean>

	onClear?: () => void
	clearDisabled?: Ref<boolean> | ComputedRef<boolean>
	clearDisabledTooltip?: string | Ref<string | undefined> | ComputedRef<string | undefined>
	onDelete?: () => Promise<void>
	deleteDisabled?: Ref<boolean> | ComputedRef<boolean>
	deleteDisabledTooltip?: string

	shareDisabled?: Ref<boolean> | ComputedRef<boolean>
	/** Removes the share button, which uploads the log to a third-party service. */
	hideShare?: boolean

	emptyStateType?: 'server' | 'instance' | 'self-hosted'

	hostTerminal?: ConsoleHostTerminal

	links?: ConsoleLink[]

	crashAnalysis?: Ref<Mclogs.Insights.v1.InsightsResponse | null>
	onDismissCrash?: () => void
}

export const [injectConsoleManager, provideConsoleManager] = createContext<ConsoleManagerContext>(
	'ConsolePageLayout',
	'consoleManagerContext',
)
