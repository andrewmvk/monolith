import { defineMessages, useVIntl } from '@modrinth/ui'

import type { RelationEntry } from './content-relations'

export type RelationDirection = 'requiredBy' | 'requires'

export const relationMessages = defineMessages({
	requiredByCount: {
		id: 'app.ssh-servers.content.relations.required-by-count',
		defaultMessage: 'Required by {count, plural, one {# project} other {# projects}}',
	},
	requiresCount: {
		id: 'app.ssh-servers.content.relations.requires-count',
		defaultMessage: 'Requires {count, plural, one {# project} other {# projects}}',
	},
	requiredByName: {
		id: 'app.ssh-servers.content.relations.required-by-name',
		defaultMessage: 'Required by {name}',
	},
	requiresName: {
		id: 'app.ssh-servers.content.relations.requires-name',
		defaultMessage: 'Requires {name}',
	},
	requiredByEnabled: {
		id: 'app.ssh-servers.content.relations.required-by-enabled',
		defaultMessage:
			'Required by {count, plural, one {# enabled project} other {# enabled projects}}',
	},
	revealHint: {
		id: 'app.ssh-servers.content.relations.reveal-hint',
		defaultMessage: 'Select one to show it in the list.',
	},
	disabled: {
		id: 'app.ssh-servers.content.relations.disabled',
		defaultMessage: 'Disabled',
	},
})

/** The wording of how installed content depends on each other, shared by the warnings and the row pills. */
export function useRelationText() {
	const { formatMessage } = useVIntl()

	/** The count wording, used as the accessible name and the heading of a list. */
	function relationLabel(direction: RelationDirection, count: number) {
		return formatMessage(
			direction === 'requiredBy'
				? relationMessages.requiredByCount
				: relationMessages.requiresCount,
			{ count },
		)
	}

	/** A short tooltip: the name when there is only one project, the count otherwise. */
	function relationSummary(direction: RelationDirection, entries: RelationEntry[]) {
		const [only] = entries
		if (entries.length === 1 && only) {
			return formatMessage(
				direction === 'requiredBy'
					? relationMessages.requiredByName
					: relationMessages.requiresName,
				{ name: only.title },
			)
		}
		return relationLabel(direction, entries.length)
	}

	function requiredByEnabledLabel(count: number) {
		return formatMessage(relationMessages.requiredByEnabled, { count })
	}

	return { relationLabel, relationSummary, requiredByEnabledLabel }
}
