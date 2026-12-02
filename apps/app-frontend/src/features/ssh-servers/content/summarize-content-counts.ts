import { defineMessages, type VIntlFormatters } from '@modrinth/ui'

const messages = defineMessages({
	mods: {
		id: 'app.ssh-servers.content-counts.mods',
		defaultMessage: '{count, plural, one {# mod} other {# mods}}',
	},
	plugins: {
		id: 'app.ssh-servers.content-counts.plugins',
		defaultMessage: '{count, plural, one {# plugin} other {# plugins}}',
	},
	datapacks: {
		id: 'app.ssh-servers.content-counts.datapacks',
		defaultMessage: '{count, plural, one {# data pack} other {# data packs}}',
	},
	resourcepacks: {
		id: 'app.ssh-servers.content-counts.resourcepacks',
		defaultMessage: '{count, plural, one {# resource pack} other {# resource packs}}',
	},
	shaders: {
		id: 'app.ssh-servers.content-counts.shaders',
		defaultMessage: '{count, plural, one {# shader} other {# shaders}}',
	},
})

const KINDS = ['mods', 'plugins', 'datapacks', 'resourcepacks', 'shaders'] as const

export type ContentCounts = Record<(typeof KINDS)[number], number>

/** What a modpack holds, such as "3 mods, 2 plugins", leaving out the kinds it has none of. */
export function summarizeContentCounts(
	counts: ContentCounts,
	formatMessage: VIntlFormatters['formatMessage'],
) {
	return KINDS.filter((kind) => counts[kind] > 0)
		.map((kind) => formatMessage(messages[kind], { count: counts[kind] }))
		.join(', ')
}
