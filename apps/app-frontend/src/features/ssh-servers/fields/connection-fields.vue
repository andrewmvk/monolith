<template>
	<div class="flex flex-col gap-6">
		<div class="flex flex-col gap-2">
			<span v-if="framed" class="font-display text-lg font-semibold text-contrast">
				{{ formatMessage(messages.sftpHeading) }}
			</span>
			<div class="flex flex-col gap-6" :class="framed ? 'rounded-xl bg-surface-3 p-4' : undefined">
				<div class="grid grid-cols-[minmax(0,1fr)_7rem] gap-3">
					<FormField
						id="ssh-server-host"
						v-slot="{ input }"
						:label="formatMessage(messages.hostLabel)"
						:error="form.errors.host"
					>
						<Input
							v-model="form.host.value"
							v-bind="input"
							name="host"
							autocomplete="off"
							:placeholder="formatMessage(messages.hostPlaceholder)"
						/>
					</FormField>
					<FormField
						id="ssh-server-port"
						v-slot="{ input }"
						:label="formatMessage(messages.portLabel)"
						:error="form.errors.port"
					>
						<Input
							v-model="form.port.value"
							v-bind="input"
							type="number"
							name="port"
							:min="1"
							:max="65535"
						/>
					</FormField>
				</div>

				<FormField
					id="ssh-server-username"
					v-slot="{ input }"
					:label="formatMessage(commonMessages.usernameLabel)"
					:error="form.errors.username"
				>
					<Input v-model="form.username.value" v-bind="input" name="username" autocomplete="off" />
				</FormField>

				<div class="flex flex-col gap-2">
					<span class="text-base font-medium text-contrast">{{
						formatMessage(messages.authLabel)
					}}</span>
					<SegmentedControl
						v-model="form.authMethod.value"
						:items="authMethods"
						:format-label="formatAuthMethod"
						:aria-label="formatMessage(messages.authLabel)"
						:disabled="form.submitting.value"
						full-width
						equal-width
					/>
				</div>

				<FormField
					v-if="form.authMethod.value === 'password'"
					id="ssh-server-password"
					v-slot="{ input }"
					:label="formatMessage(commonMessages.passwordLabel)"
					:error="form.errors.password"
					:help="formatMessage(messages.secretStorageNote)"
				>
					<Input
						v-model="form.password.value"
						v-bind="input"
						type="password"
						name="password"
						autocomplete="new-password"
						:placeholder="
							form.server.value?.has_secret && form.server.value.auth_method === 'password'
								? formatMessage(messages.savedSecretPlaceholder)
								: undefined
						"
					/>
				</FormField>

				<template v-else>
					<FormField
						id="ssh-server-key-path"
						v-slot="{ input }"
						:label="formatMessage(messages.authKeyFile)"
						:error="form.errors.keyPath"
					>
						<div class="flex items-center gap-2">
							<Input
								v-model="form.keyPath.value"
								v-bind="input"
								name="private-key-path"
								autocomplete="off"
								wrapper-class="min-w-0 flex-1"
								:placeholder="formatMessage(messages.keyFilePlaceholder)"
							/>
							<Button :disabled="form.submitting.value" @click="form.chooseKeyFile">
								<FolderOpenIcon aria-hidden="true" />
								{{ formatMessage(messages.chooseFile) }}
							</Button>
						</div>
					</FormField>
					<FormField
						id="ssh-server-passphrase"
						v-slot="{ input }"
						:label="formatMessage(messages.passphraseLabel)"
						:help="formatMessage(messages.secretStorageNote)"
					>
						<Input
							v-model="form.passphrase.value"
							v-bind="input"
							type="password"
							name="passphrase"
							autocomplete="new-password"
							:placeholder="
								form.hasSavedPassphrase.value && !form.clearPassphrase.value
									? formatMessage(messages.savedSecretPlaceholder)
									: formatMessage(messages.passphrasePlaceholder)
							"
						/>
						<Checkbox
							v-if="form.hasSavedPassphrase.value"
							v-model="form.clearPassphrase.value"
							:label="formatMessage(messages.removeSavedPassphrase)"
							:disabled="form.submitting.value || form.passphrase.value.length > 0"
						/>
					</FormField>
				</template>
			</div>
		</div>

		<div class="flex flex-col gap-2">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<div class="flex min-w-0 flex-col">
					<span class="font-display text-lg font-semibold text-contrast">{{
						formatMessage(messages.hostKeyLabel)
					}}</span>
					<span
						v-if="form.trustedFingerprint.value"
						class="break-all font-mono text-sm text-secondary"
					>
						{{
							formatMessage(messages.hostKeyTrusted, { fingerprint: form.trustedFingerprint.value })
						}}
					</span>
					<span v-else class="text-secondary">{{ formatMessage(messages.hostKeyNotTrusted) }}</span>
				</div>
				<Button
					:loading="form.testing.value"
					:disabled="form.submitting.value"
					@click="form.runTest"
				>
					<PlugIcon aria-hidden="true" />
					{{ formatMessage(messages.testConnection) }}
				</Button>
			</div>
		</div>
	</div>
	<HostKeyPrompt ref="hostKeyPrompt" @trust="form.trustFingerprint" />
</template>

<script setup lang="ts">
import { FolderOpenIcon, PlugIcon } from '@modrinth/assets'
import {
	Button,
	Checkbox,
	commonMessages,
	defineMessages,
	Input,
	SegmentedControl,
	useVIntl,
} from '@modrinth/ui'
import { ref, watch } from 'vue'

import type { SshAuthMethod } from '@/platform/app-lib/ssh-servers/types'

import HostKeyPrompt from '../host-key-prompt.vue'
import { injectSshServerForm } from '../server-form'
import FormField from './form-field.vue'

defineProps<{
	/** Groups the connection fields under a heading in a card, as the settings pages do. */
	framed?: boolean
}>()

const authMethods: SshAuthMethod[] = ['password', 'key_file']

const { formatMessage } = useVIntl()
const form = injectSshServerForm()
const hostKeyPrompt = ref<InstanceType<typeof HostKeyPrompt>>()

const messages = defineMessages({
	hostLabel: { id: 'app.ssh-servers.connection.host-label', defaultMessage: 'SSH host' },
	hostPlaceholder: {
		id: 'app.ssh-servers.connection.host-placeholder',
		defaultMessage: 'mc.example.com or 203.0.113.10',
	},
	portLabel: { id: 'app.ssh-servers.connection.port-label', defaultMessage: 'SSH port' },
	authLabel: { id: 'app.ssh-servers.connection.auth-label', defaultMessage: 'Authentication' },
	authKeyFile: {
		id: 'app.ssh-servers.connection.auth-key-file',
		defaultMessage: 'Private key file',
	},
	keyFilePlaceholder: {
		id: 'app.ssh-servers.connection.key-file-placeholder',
		defaultMessage: 'Choose your private key',
	},
	chooseFile: { id: 'app.java-selector.browse', defaultMessage: 'Browse' },
	passphraseLabel: {
		id: 'app.ssh-servers.connection.passphrase-label',
		defaultMessage: 'Key passphrase (optional)',
	},
	passphrasePlaceholder: {
		id: 'app.ssh-servers.connection.passphrase-placeholder',
		defaultMessage: 'Only needed if the key is encrypted',
	},
	removeSavedPassphrase: {
		id: 'app.ssh-servers.connection.remove-saved-passphrase',
		defaultMessage: 'Remove the saved passphrase',
	},
	savedSecretPlaceholder: {
		id: 'app.ssh-servers.connection.saved-secret-placeholder',
		defaultMessage: 'Saved. Leave blank to keep it.',
	},
	secretStorageNote: {
		id: 'app.ssh-servers.connection.secret-storage-note',
		defaultMessage:
			'Saved encrypted on this device only. It is never sent anywhere except to your server.',
	},
	sftpHeading: { id: 'app.ssh-servers.connection.sftp-heading', defaultMessage: 'SFTP' },
	hostKeyLabel: { id: 'app.ssh-servers.connection.host-key-label', defaultMessage: 'Host key' },
	hostKeyTrusted: {
		id: 'app.ssh-servers.connection.host-key-trusted',
		defaultMessage: 'Trusted: {fingerprint}',
	},
	hostKeyNotTrusted: {
		id: 'app.ssh-servers.connection.host-key-not-trusted',
		defaultMessage: 'Not trusted yet. Test the connection to review the server key.',
	},
	testConnection: {
		id: 'app.ssh-servers.connection.test-connection',
		defaultMessage: 'Test connection',
	},
})

function formatAuthMethod(method: SshAuthMethod) {
	return formatMessage(method === 'password' ? commonMessages.passwordLabel : messages.authKeyFile)
}

watch(form.pendingHostKey, (request) => {
	if (!request) return
	hostKeyPrompt.value?.show(request)
	form.pendingHostKey.value = undefined
})
</script>
