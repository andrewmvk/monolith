import type { Labrinth } from '@modrinth/api-client'
import { useQuery } from '@tanstack/vue-query'
import { computed, type MaybeRefOrGetter, toValue } from 'vue'

import { isCurseForgeId, toProjectStub } from '@/features/curseforge/adapters'
import { get_project } from '@/helpers/cache'
import { getCurseForgeProject } from '@/platform/app-lib/curseforge/commands'
import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

/**
 * The project of the modpack a server is linked to, from Modrinth or CurseForge, for its icon,
 * title and link.
 */
export function useSshModpackProject(server: MaybeRefOrGetter<SshServer | undefined>) {
	const projectId = computed(() => toValue(server)?.modpack?.project_id ?? null)
	return useQuery({
		networkMode: 'always' as const,
		queryKey: computed(() => ['ssh-modpack', 'project', projectId.value] as const),
		queryFn: async () => {
			const id = projectId.value!
			if (!isCurseForgeId(id)) {
				return (await get_project(id, 'must_revalidate')) as Labrinth.Projects.v2.Project
			}
			const project = await getCurseForgeProject(id)
			return toProjectStub({
				id: project.id,
				slug: project.slug,
				title: project.name,
				icon_url: project.icon_url,
			})
		},
		enabled: computed(() => !!projectId.value),
		staleTime: 5 * 60 * 1000,
	})
}
