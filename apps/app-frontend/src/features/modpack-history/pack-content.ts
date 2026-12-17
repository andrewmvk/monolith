import { type ContentItem, type ContentSource, defineMessages, useVIntl } from '@modrinth/ui'
import { computed } from 'vue'

interface PackLabel {
	id: string
	slug: string
	name: string
	iconUrl: string | undefined
}

const messages = defineMessages({
	fromModpack: { id: 'modpack-history.content.from-modpack', defaultMessage: 'From {pack}' },
	allContent: { id: 'modpack-history.content.all-content', defaultMessage: 'All content' },
})

export function isModpackContentItem(item: ContentItem): boolean {
	return item.source_kind === 'modrinth_modpack' || item.source_kind === 'imported_modpack'
}

export function usePackContentLabels(pack: () => PackLabel | null) {
	const { formatMessage } = useVIntl()

	return {
		source: computed<ContentSource | undefined>(() => {
			const linked = pack()
			if (!linked) return undefined
			return {
				project: {
					id: linked.id,
					slug: linked.slug,
					title: formatMessage(messages.fromModpack, { pack: linked.name }),
					icon_url: linked.iconUrl,
				},
			}
		}),
		heading: computed(() => formatMessage(messages.allContent)),
	}
}
