import { onMounted, ref } from 'vue'

import { useAppEvent } from '@/composables/use-app-event'
import { get_by_instance_id } from '@/helpers/process'

/** Whether the game of an instance is running right now. */
export function useInstanceRunning(instanceId: () => string) {
	const running = ref(false)

	useAppEvent('process', (event) => {
		if (event.instance_id === instanceId()) running.value = event.event === 'launched'
	})

	onMounted(async () => {
		const processes: unknown[] = await get_by_instance_id(instanceId()).catch(() => [])
		running.value = processes.length > 0
	})

	return running
}
