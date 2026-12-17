import {
	curseforgeAvailable,
	getCurseForgeCategories,
	getCurseForgeDescription,
	getCurseForgeFiles,
	getCurseForgeProject,
} from '@/platform/app-lib/curseforge/commands'
import type { CurseForgeProjectType } from '@/platform/app-lib/curseforge/types'

export const curseforgeKeys = {
	all: ['curseforge'] as const,
	available: () => [...curseforgeKeys.all, 'available'] as const,
	categories: (projectType: string) => [...curseforgeKeys.all, 'categories', projectType] as const,
	project: (projectId: string) => [...curseforgeKeys.all, 'project', projectId] as const,
	description: (projectId: string) => [...curseforgeKeys.all, 'description', projectId] as const,
	files: (projectId: string) => [...curseforgeKeys.all, 'files', projectId] as const,
}

/** Whether the build has a key. It cannot change while the app runs. */
export const curseforgeAvailableQueryOptions = () => ({
	networkMode: 'always' as const,
	queryKey: curseforgeKeys.available(),
	queryFn: curseforgeAvailable,
	staleTime: Infinity,
	retry: false,
})

export const curseforgeCategoriesQueryOptions = (
	projectType: CurseForgeProjectType,
	enabled: boolean,
) => ({
	queryKey: curseforgeKeys.categories(projectType),
	queryFn: () => getCurseForgeCategories(projectType),
	enabled,
	staleTime: 60 * 60 * 1000,
})

export const curseforgeProjectQueryOptions = (projectId: string) => ({
	queryKey: curseforgeKeys.project(projectId),
	queryFn: () => getCurseForgeProject(projectId),
	staleTime: 5 * 60 * 1000,
})

export const curseforgeDescriptionQueryOptions = (projectId: string) => ({
	queryKey: curseforgeKeys.description(projectId),
	queryFn: () => getCurseForgeDescription(projectId),
	staleTime: 5 * 60 * 1000,
})

export const curseforgeFilesQueryOptions = (projectId: string) => ({
	queryKey: curseforgeKeys.files(projectId),
	queryFn: () => getCurseForgeFiles(projectId),
	staleTime: 2 * 60 * 1000,
})
