import type { Labrinth } from '@modrinth/api-client'
import {
	type BrowseSourceOption,
	defineMessages,
	type FilterValue,
	type ServerContentEnvironment,
	type Tags,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, type ComputedRef, type Ref, ref, watch } from 'vue'
import { useRoute } from 'vue-router'

import { searchCurseForge } from '@/platform/app-lib/curseforge/commands'

import { type ContentSource, toCurseForgeProjectType, toSearchHit } from './adapters'
import { curseforgeAvailableQueryOptions, curseforgeCategoriesQueryOptions } from './queries'
import {
	buildSearchRequest,
	CURSEFORGE_LOADERS,
	CURSEFORGE_UNSUPPORTED_FILTER_TYPES,
	effectiveFilters,
} from './search'

const messages = defineMessages({
	modrinth: {
		id: 'app.browse.source.modrinth',
		defaultMessage: 'Modrinth',
	},
	curseforge: {
		id: 'app.browse.source.curseforge',
		defaultMessage: 'CurseForge',
	},
	unavailable: {
		id: 'app.browse.source.curseforge.unavailable',
		defaultMessage: 'This build of the app has no CurseForge access',
	},
	noContentOfType: {
		id: 'app.browse.source.curseforge.no-content-of-type',
		defaultMessage: 'CurseForge has no content of this type',
	},
	hostingServer: {
		id: 'app.browse.source.curseforge.hosting-server',
		defaultMessage: 'CurseForge content cannot be installed on Modrinth Hosting servers',
	},
})

export interface UseCurseForgeBrowseOptions {
	projectType: Ref<string>
	/** Set when content is being installed on a Modrinth Hosting server, which has no CurseForge. */
	hostingServerContext: ComputedRef<boolean>
}

export interface CurseForgeSearchState {
	query: string
	sort: string
	page: number
	perPage: number
	currentFilters: readonly FilterValue[]
	providedFilters: readonly FilterValue[]
	overriddenTypes: readonly string[]
	/** The environment chosen in the server panel, when it has one. */
	serverEnvironment?: ServerContentEnvironment | null
}

/**
 * CurseForge as a second source of the browse page: the source selector, the filters and
 * categories CurseForge has, and its results in the shape of the Modrinth ones.
 */
export function useCurseForgeBrowse(options: UseCurseForgeBrowseOptions) {
	const { formatMessage } = useVIntl()
	const route = useRoute()

	const availableQuery = useQuery(curseforgeAvailableQueryOptions())
	const available = computed(() => availableQuery.data.value === true)
	const chosen = ref<ContentSource>(route.query.src === 'curseforge' ? 'curseforge' : 'modrinth')
	const curseForgeType = computed(() => toCurseForgeProjectType(options.projectType.value))

	const blockedReason = computed(() => {
		if (!available.value) return formatMessage(messages.unavailable)
		if (options.hostingServerContext.value) return formatMessage(messages.hostingServer)
		return undefined
	})
	const usable = computed(() => !blockedReason.value && !!curseForgeType.value)
	const isActive = computed(() => chosen.value === 'curseforge' && usable.value)

	const source = computed<string>({
		get: () => (isActive.value ? 'curseforge' : 'modrinth'),
		set: (value) => {
			chosen.value = value === 'curseforge' ? 'curseforge' : 'modrinth'
		},
	})
	const sourceOptions = computed<BrowseSourceOption[]>(() =>
		curseForgeType.value
			? [
					{ value: 'modrinth', label: formatMessage(messages.modrinth) },
					{
						value: 'curseforge',
						label: formatMessage(messages.curseforge),
						disabled: !!blockedReason.value,
					},
				]
			: [],
	)

	const categoriesQuery = useQuery(
		computed(() => curseforgeCategoriesQueryOptions(curseForgeType.value ?? 'mod', isActive.value)),
	)
	const categories = computed(() => categoriesQuery.data.value ?? [])

	const websiteUrls = new Map<string, string>()

	function tagsFor(base: Tags): Tags {
		if (!isActive.value) return base
		return {
			gameVersions: base.gameVersions,
			loaders: base.loaders.filter((loader) => CURSEFORGE_LOADERS.includes(loader.name)),
			categories: categories.value.map(
				(category): Labrinth.Tags.v2.Category => ({
					icon: category.icon_url ?? '',
					name: category.slug,
					project_type: options.projectType.value,
					header: 'categories',
				}),
			),
		}
	}

	const hiddenFilterTypes = computed(() =>
		isActive.value ? CURSEFORGE_UNSUPPORTED_FILTER_TYPES : [],
	)

	async function search(state: CurseForgeSearchState) {
		const projectType = curseForgeType.value
		if (!projectType) throw new Error(formatMessage(messages.noContentOfType))
		const result = await searchCurseForge(
			buildSearchRequest({
				projectType,
				query: state.query,
				sort: state.sort,
				page: state.page,
				perPage: state.perPage,
				filters: effectiveFilters(
					state.currentFilters,
					state.providedFilters,
					state.overriddenTypes,
				),
				categories: categories.value,
				serverEnvironment: state.serverEnvironment,
			}),
		)
		for (const project of result.hits) websiteUrls.set(project.id, project.website_url)
		return {
			hits: result.hits.map((project) => toSearchHit(project, projectType)),
			total_hits: result.total_hits,
			hits_per_page: state.perPage,
		}
	}

	function websiteUrl(projectId: string) {
		return websiteUrls.get(projectId)
	}

	watch(
		() => route.query.src,
		(value) => {
			chosen.value = value === 'curseforge' ? 'curseforge' : 'modrinth'
		},
	)

	return {
		isActive,
		source,
		sourceOptions,
		sourceTooltip: blockedReason,
		tagsFor,
		hiddenFilterTypes,
		search,
		websiteUrl,
	}
}
