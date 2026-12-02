<template>
	<EmptyState
		:type="unreachable ? 'no-connection' : 'error'"
		:heading="heading"
		:class="{ '!p-0': compact }"
	>
		<template #description>
			<span class="block max-w-xl">{{ description }}</span>
			<span v-if="reviewError" class="mt-2 block text-red">{{ reviewError }}</span>
		</template>
		<template #actions>
			<Button
				v-if="reviewsHostKey"
				type="colored"
				color="brand"
				:disabled="reviewing"
				@click="reviewHostKey"
			>
				<SpinnerIcon v-if="reviewing" class="animate-spin" aria-hidden="true" />
				<ShieldCheckIcon v-else aria-hidden="true" />
				{{ formatMessage(messages.reviewHostKey) }}
			</Button>
			<Button v-if="editsConnection" type="outlined" @click="serverPage.openSettings('advanced')">
				<SettingsIcon aria-hidden="true" />
				{{ formatMessage(messages.editConnection) }}
			</Button>
			<Button
				:type="reviewsHostKey ? 'outlined' : 'colored'"
				:color="reviewsHostKey ? undefined : 'brand'"
				:disabled="retrying"
				@click="emit('retry')"
			>
				<SpinnerIcon v-if="retrying" class="animate-spin" aria-hidden="true" />
				<RefreshCwIcon v-else aria-hidden="true" />
				{{ formatMessage(commonMessages.retryButton) }}
			</Button>
		</template>
	</EmptyState>
	<HostKeyPrompt ref="hostKeyPrompt" @trust="trust" />
</template>

<script setup lang="ts">
import { RefreshCwIcon, SettingsIcon, ShieldCheckIcon, SpinnerIcon } from '@modrinth/assets'
import { Button, commonMessages, defineMessages, EmptyState, useVIntl } from '@modrinth/ui'
import { computed, ref } from 'vue'

import { testSshConnection } from '@/platform/app-lib/ssh-servers/commands'
import type { SshServer, SshServerDraft } from '@/platform/app-lib/ssh-servers/types'

import { describeSshError, sshErrorCode } from '../error-messages'
import HostKeyPrompt from '../host-key-prompt.vue'
import { injectSshServerPage } from '../pages/context'
import { useSshServerMutations } from '../use-ssh-server-mutations'

const props = defineProps<{
	server: SshServer
	error: unknown
	retrying: boolean
	/** Drops the space above the illustration, for a screen that sits right under a title. */
	compact?: boolean
}>()

const emit = defineEmits<{
	retry: []
}>()

const { formatMessage } = useVIntl()
const serverPage = injectSshServerPage()
const { trustHostKey } = useSshServerMutations()

const messages = defineMessages({
	unknownHostKeyHeading: {
		id: 'app.ssh-servers.files.problem.unknown-host-key-heading',
		defaultMessage: 'Trust this server to continue',
	},
	changedHostKeyHeading: {
		id: 'app.ssh-servers.files.problem.changed-host-key-heading',
		defaultMessage: 'The host key of this server changed',
	},
	signInHeading: {
		id: 'app.ssh-servers.files.problem.sign-in-heading',
		defaultMessage: 'Could not sign in to the server',
	},
	unreachableHeading: {
		id: 'app.ssh-servers.files.problem.unreachable-heading',
		defaultMessage: 'Could not reach the server',
	},
	sftpHeading: {
		id: 'app.ssh-servers.files.problem.sftp-heading',
		defaultMessage: 'Files are not available on this server',
	},
	reviewHostKey: {
		id: 'app.ssh-servers.files.problem.review-host-key',
		defaultMessage: 'Review host key',
	},
	editConnection: {
		id: 'app.ssh-servers.files.problem.edit-connection',
		defaultMessage: 'Edit connection',
	},
})

const hostKeyPrompt = ref<InstanceType<typeof HostKeyPrompt>>()
const reviewing = ref(false)
const reviewError = ref<string>()

const code = computed(() => sshErrorCode(props.error))
const reviewsHostKey = computed(
	() => code.value === 'ssh_host_key_unknown' || code.value === 'ssh_host_key_changed',
)
const unreachable = computed(
	() => code.value === 'ssh_connection_failed' || code.value === 'ssh_disconnected',
)
const editsConnection = computed(() => code.value !== 'ssh_sftp_unavailable')

const heading = computed(() => {
	switch (code.value) {
		case 'ssh_host_key_unknown':
			return formatMessage(messages.unknownHostKeyHeading)
		case 'ssh_host_key_changed':
			return formatMessage(messages.changedHostKeyHeading)
		case 'ssh_sftp_unavailable':
			return formatMessage(messages.sftpHeading)
		case 'ssh_connection_failed':
		case 'ssh_disconnected':
			return formatMessage(messages.unreachableHeading)
		default:
			return formatMessage(messages.signInHeading)
	}
})
const description = computed(() => describeSshError(props.error, formatMessage))

function toDraft(server: SshServer): SshServerDraft {
	return {
		name: server.name,
		host: server.host,
		port: server.port,
		username: server.username,
		auth_method: server.auth_method,
		private_key_path: server.private_key_path,
		secret: { type: 'keep' },
		host_key_fingerprint: server.host_key_fingerprint,
		remote_root: server.remote_root,
		capabilities: server.capabilities,
		join_address: server.join_address,
		game_version: server.game_version,
		loader: server.loader,
		loader_version: server.loader_version,
	}
}

/**
 * Asks the server for its host key and lets the user decide whether to trust it. Nothing secret
 * is sent: a connection with an untrusted key stops before authenticating.
 */
async function reviewHostKey() {
	reviewing.value = true
	reviewError.value = undefined
	try {
		const result = await testSshConnection(props.server.id, toDraft(props.server))
		if (result.status === 'success') {
			emit('retry')
			return
		}
		hostKeyPrompt.value?.show({
			host: props.server.host,
			port: props.server.port,
			fingerprint: result.host_key_fingerprint,
			expectedFingerprint:
				result.status === 'host_key_changed' ? result.expected_fingerprint : undefined,
		})
	} catch (error) {
		reviewError.value = describeSshError(error, formatMessage)
	} finally {
		reviewing.value = false
	}
}

async function trust(fingerprint: string) {
	try {
		await trustHostKey.mutateAsync({ id: props.server.id, fingerprint })
		emit('retry')
	} catch (error) {
		reviewError.value = describeSshError(error, formatMessage)
	}
}
</script>
