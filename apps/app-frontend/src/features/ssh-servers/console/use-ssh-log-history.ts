import {
	type ConsoleLink,
	defineMessages,
	type LogLine,
	textToLogLine,
	useVIntl,
} from '@modrinth/ui'
import { type MaybeRefOrGetter, toValue } from 'vue'
import { useRouter } from 'vue-router'

import { getSshLogSnapshot } from '@/platform/app-lib/ssh-console/commands'

import { sshServerPath } from '../use-ssh-server-details'
import { eulaHintLine, refusesEula } from './use-ssh-eula-hint'

const LOG_FILE = 'latest.log'

const messages = defineMessages({
	note: {
		id: 'app.ssh-servers.console.history-note',
		defaultMessage: 'Last lines of {file}. Open it to read the whole log.',
	},
})

/**
 * The last lines of the server's log, for the host terminal to show when it opens. They are read
 * from the file at that moment, so they hold what the server wrote before it stopped even when the
 * live log did not receive it. The name of the log file in the last line opens it in the files tab.
 */
export function useSshLogHistory(serverId: MaybeRefOrGetter<string>) {
	const { formatMessage } = useVIntl()
	const router = useRouter()

	async function loadHistory(): Promise<LogLine[]> {
		const lines = (await getSshLogSnapshot(toValue(serverId))).map(textToLogLine)
		if (lines.length === 0) return []
		if (refusesEula(lines)) lines.push(eulaHintLine(formatMessage))
		lines.push({ text: formatMessage(messages.note, { file: LOG_FILE }), level: 'debug' })
		return lines
	}

	const links: ConsoleLink[] = [
		{
			text: LOG_FILE,
			onActivate: () =>
				void router.push({
					path: `${sshServerPath(toValue(serverId))}/files`,
					query: { path: '/logs', editing: `/logs/${LOG_FILE}` },
				}),
		},
	]

	return { loadHistory, links }
}
