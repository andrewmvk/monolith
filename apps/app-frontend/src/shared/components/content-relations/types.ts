/** One installed item as the relation lists show it. */
export interface RelationEntry {
	/** The id of the item's row in the content table. */
	path: string
	title: string
	iconUrl: string | undefined
	enabled: boolean
	/** Whether the content table has a row for it. Modpack content is not listed while a pack is linked. */
	listed: boolean
}

/** The linked installed content of one item, as lists ordered by title. */
export interface ContentRelationEntries {
	requiredBy: RelationEntry[]
	requires: RelationEntry[]
}

export const NO_RELATION_ENTRIES: ContentRelationEntries = { requiredBy: [], requires: [] }
