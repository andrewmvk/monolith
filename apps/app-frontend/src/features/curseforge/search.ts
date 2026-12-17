import { type FilterValue, LOADER_FILTER_TYPES, type ServerContentEnvironment } from '@modrinth/ui'

import type {
	CurseForgeCategory,
	CurseForgeEnvironmentFilter,
	CurseForgeProjectType,
	CurseForgeSearchRequest,
} from '@/platform/app-lib/curseforge/types'

/** The loaders CurseForge can filter mods and modpacks by. */
export const CURSEFORGE_LOADERS = ['fabric', 'forge', 'neoforge', 'quilt']

/**
 * The filters of the browse page that mean nothing for CurseForge, which has no dependency, license
 * or disclosure data to filter by.
 */
export const CURSEFORGE_UNSUPPORTED_FILTER_TYPES = [
	'compatible_dependency_project_ids',
	'license',
	'advanced',
	'project_id',
	'plugin_loader',
	'plugin_platform',
	'shader_loader',
]

/**
 * The filters in force: the ones the user chose, except those a provided filter (from the instance
 * or server being installed into) replaces, and the provided ones that were not overridden.
 */
export function effectiveFilters(
	current: readonly FilterValue[],
	provided: readonly FilterValue[],
	overriddenTypes: readonly string[],
): FilterValue[] {
	const activeProvided = provided.filter((filter) => !overriddenTypes.includes(filter.type))
	const chosen = current.filter(
		(filter) => !activeProvided.some((providedFilter) => providedFilter.type === filter.type),
	)
	return [...chosen, ...activeProvided]
}

export interface BuildSearchRequestOptions {
	projectType: CurseForgeProjectType
	query: string
	sort: string
	page: number
	perPage: number
	filters: readonly FilterValue[]
	categories: readonly CurseForgeCategory[]
	/** The environment chosen in the server panel, which replaces the environment filter. */
	serverEnvironment?: ServerContentEnvironment | null
}

const SERVER_ENVIRONMENTS: Record<ServerContentEnvironment, CurseForgeEnvironmentFilter> = {
	server_and_player: 'both',
	server: 'server_only',
	player: 'client_only',
}

/**
 * The environment a search is narrowed to: Client and Server together mean projects for both sides,
 * and one of them means projects for that side, including those for both.
 */
export function environmentOf(
	filters: readonly FilterValue[],
	serverEnvironment?: ServerContentEnvironment | null,
): CurseForgeEnvironmentFilter | undefined {
	if (serverEnvironment) return SERVER_ENVIRONMENTS[serverEnvironment]
	const chosen = filters.filter((filter) => !filter.negative && filter.type === 'environment')
	const client = chosen.some((filter) => filter.option === 'client')
	const server = chosen.some((filter) => filter.option === 'server')
	if (client && server) return 'both'
	if (client) return 'client'
	if (server) return 'server'
	return undefined
}

export function buildSearchRequest(options: BuildSearchRequestOptions): CurseForgeSearchRequest {
	const included = options.filters.filter((filter) => !filter.negative)
	const categoryIds = included
		.filter((filter) => filter.type.startsWith('category_'))
		.map((filter) => options.categories.find((category) => category.slug === filter.option)?.id)
		.filter((id): id is number => id !== undefined)
	return {
		project_type: options.projectType,
		query: options.query.trim() || undefined,
		category_ids: categoryIds,
		game_versions: included
			.filter((filter) => filter.type === 'game_version')
			.map((filter) => filter.option),
		loaders: included
			.filter((filter) => (LOADER_FILTER_TYPES as readonly string[]).includes(filter.type))
			.map((filter) => filter.option)
			.filter((loader) => CURSEFORGE_LOADERS.includes(loader)),
		environment: environmentOf(included, options.serverEnvironment),
		sort: options.sort,
		offset: (options.page - 1) * options.perPage,
		limit: options.perPage,
	}
}
