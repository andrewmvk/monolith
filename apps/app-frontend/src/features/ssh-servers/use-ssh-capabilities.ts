import { computed, type MaybeRefOrGetter, toValue } from 'vue'

import type { SshServer } from '@/platform/app-lib/ssh-servers/types'

export function useSshCapabilities(server: MaybeRefOrGetter<SshServer | undefined>) {
	return {
		commandsAvailable: computed(() => toValue(server)?.capabilities?.exec === true),
		terminalAvailable: computed(() => toValue(server)?.capabilities?.pty === true),
	}
}
