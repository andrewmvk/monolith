import { defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import type { Terminal } from '@xterm/xterm'
import { type MaybeRefOrGetter, onBeforeUnmount, toValue } from 'vue'

import {
	detachSshTerminal,
	openSshTerminal,
	resizeSshTerminal,
	writeSshTerminal,
} from '@/platform/app-lib/ssh-terminal/commands'
import type { SshTerminalEvent } from '@/platform/app-lib/ssh-terminal/types'

import { describeSshError, isSshCapabilityDenied } from '../error-messages'
import { refreshSshServerCapabilities } from '../queries'

const DIM = '\x1b[2m'
const RESET = '\x1b[0m'

const messages = defineMessages({
	openFailed: {
		id: 'app.ssh-servers.terminal.open-failed',
		defaultMessage: 'Could not open the terminal',
	},
	closed: {
		id: 'app.ssh-servers.terminal.closed',
		defaultMessage: 'Session closed. Press any key to open a new one.',
	},
	serverLog: {
		id: 'app.ssh-servers.terminal.server-log',
		defaultMessage: 'Server log',
	},
})

function decode(data: string) {
	return Uint8Array.from(atob(data), (character) => character.charCodeAt(0))
}

export function useSshHostTerminal(serverId: MaybeRefOrGetter<string>) {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const queryClient = useQueryClient()

	let screen: Terminal | undefined
	let attachment = 0
	let ended = false
	let reopening = false
	let pendingServerLog: string[] = []

	function handle(mine: number, event: SshTerminalEvent) {
		if (mine !== attachment || !screen) return
		if (event.type === 'output') {
			screen.write(decode(event.data))
			return
		}
		ended = true
		screen.write(`\r\n${DIM}[${formatMessage(messages.closed)}]${RESET}\r\n`)
	}

	async function open() {
		const current = screen
		if (!current) return
		const mine = attachment
		ended = false
		try {
			await openSshTerminal(
				toValue(serverId),
				current.cols,
				current.rows,
				takeServerLog(),
				(event) => handle(mine, event),
			)
			if (mine === attachment) {
				void resizeSshTerminal(toValue(serverId), current.cols, current.rows).catch(() => undefined)
			}
		} catch (error) {
			if (mine !== attachment) return
			ended = true
			if (isSshCapabilityDenied(error)) {
				void refreshSshServerCapabilities(queryClient, toValue(serverId))
			}
			addNotification({
				type: 'error',
				title: formatMessage(messages.openFailed),
				text: describeSshError(error, formatMessage),
			})
		}
	}

	function takeServerLog(): string | null {
		if (pendingServerLog.length === 0) return null
		const lines = pendingServerLog.map((line) => line.replace(/\r/g, ''))
		pendingServerLog = []
		return `${DIM}-- ${formatMessage(messages.serverLog)} --\r\n${lines.join('\r\n')}${RESET}\r\n`
	}

	function showServerLog(lines: string[]) {
		pendingServerLog = lines
	}

	function attach(terminal: Terminal) {
		attachment++
		screen = terminal
		void open()
	}

	function detach() {
		if (!screen) return
		attachment++
		screen = undefined
		void detachSshTerminal(toValue(serverId)).catch(() => undefined)
	}

	async function onData(data: string) {
		if (!screen) return
		if (ended) {
			if (reopening) return
			reopening = true
			screen.reset()
			await open()
			reopening = false
			return
		}
		try {
			await writeSshTerminal(toValue(serverId), data)
		} catch {
			ended = true
		}
	}

	function onResize(cols: number, rows: number) {
		if (screen && !ended) {
			void resizeSshTerminal(toValue(serverId), cols, rows).catch(() => undefined)
		}
	}

	onBeforeUnmount(detach)

	return { attach, detach, onData, onResize, showServerLog }
}
