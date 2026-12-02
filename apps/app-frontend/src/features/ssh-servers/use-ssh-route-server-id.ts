import { computed, ref, watch } from 'vue'
import { useRoute } from 'vue-router'

/**
 * The id of the saved server in the current route. The pages of a server stay mounted while the
 * route to another page, such as the browse page, is still loading, and by then the route has no
 * server id anymore. The last id is kept so a page that is on its way out does not look for a
 * server that does not exist.
 */
export function useSshRouteServerId() {
	const route = useRoute()
	const current = computed(() => {
		const raw = route.params.serverId
		return Array.isArray(raw) ? (raw[0] ?? '') : (raw ?? '')
	})
	const lastKnown = ref(current.value)
	watch(current, (id) => {
		if (id) lastKnown.value = id
	})
	return computed(() => current.value || lastKnown.value)
}
