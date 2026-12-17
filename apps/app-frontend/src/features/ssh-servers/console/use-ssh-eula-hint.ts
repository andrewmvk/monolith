import { type ConsoleLink, defineMessages, type LogLine, useVIntl } from '@modrinth/ui'
import { type MaybeRefOrGetter, type Ref, toValue, watch } from 'vue'
import { useRouter } from 'vue-router'

import { sshServerPath } from '../use-ssh-server-details'

const EULA_FILE = 'eula.txt'
const EULA_REFUSED = /agree to the eula/i

const messages = defineMessages({
	hint: {
		id: 'app.ssh-servers.console.eula-hint',
		defaultMessage:
			'The Minecraft EULA is not accepted yet. Open {file} and set eula=true to start the server.',
	},
})

/** Whether the log says that the server stopped because its EULA is not accepted. */
export function refusesEula(lines: LogLine[]) {
	return lines.some((line) => EULA_REFUSED.test(line.text))
}

/** The line that tells the owner where to accept the EULA. */
export function eulaHintLine(formatMessage: ReturnType<typeof useVIntl>['formatMessage']): LogLine {
	return { text: formatMessage(messages.hint, { file: EULA_FILE }), level: 'warn' }
}

/**
 * Adds a line to the console after the server says it did not start because its EULA is not
 * accepted, and makes the name of the file in that line a link to it in the files tab.
 */
export function useSshEulaHint(options: {
	serverId: MaybeRefOrGetter<string>
	lines: Ref<LogLine[]>
	addLines: (lines: LogLine[]) => void
}) {
	const { formatMessage } = useVIntl()
	const router = useRouter()

	let scannedLines: LogLine[] | undefined
	let scanned = 0
	let hinted = false

	watch(options.lines, (lines) => {
		if (lines !== scannedLines) {
			scannedLines = lines
			scanned = 0
			hinted = false
		}
		const fresh = lines.slice(scanned)
		scanned = lines.length
		if (hinted || !refusesEula(fresh)) return
		hinted = true
		options.addLines([eulaHintLine(formatMessage)])
	})

	const links: ConsoleLink[] = [
		{
			text: EULA_FILE,
			onActivate: () =>
				void router.push({
					path: `${sshServerPath(toValue(options.serverId))}/files`,
					query: { path: '/', editing: `/${EULA_FILE}` },
				}),
		},
	]

	return { links }
}
