<template>
	<div class="flex flex-col gap-6">
		<div class="flex flex-col gap-2">
			<span v-if="framed" class="text-lg font-semibold text-contrast">
				{{ formatMessage(messages.sftpHeading) }}
			</span>
			<div
				class="flex flex-col gap-6"
				:class="
					framed ? 'rounded-2xl border border-solid border-surface-5 bg-surface-3 p-4' : undefined
				"
			>
				<div class="grid grid-cols-[minmax(0,1fr)_7rem] gap-3">
					<div class="flex flex-col gap-2.5">
						<label for="ssh-server-host" class="m-0 text-lg font-semibold text-contrast">
							{{ formatMessage(messages.hostLabel) }}
						</label>
						<Input
							id="ssh-server-host"
							v-model="form.host.value"
							name="host"
							autocomplete="off"
							:placeholder="formatMessage(messages.hostPlaceholder)"
							:disabled="form.submitting.value"
							:error="Boolean(form.errors.host)"
							:aria-describedby="form.errors.host ? 'ssh-server-host-error' : undefined"
						/>
						<p v-if="form.errors.host" id="ssh-server-host-error" class="m-0 text-red">
							{{ form.errors.host }}
						</p>
					</div>
					<div class="flex flex-col gap-2.5">
						<label for="ssh-server-port" class="m-0 text-lg font-semibold text-contrast">
							{{ formatMessage(messages.portLabel) }}
						</label>
						<Input
							id="ssh-server-port"
							v-model="form.port.value"
							type="number"
							name="port"
							:min="1"
							:max="65535"
							:disabled="form.submitting.value"
							:error="Boolean(form.errors.port)"
							:aria-describedby="form.errors.port ? 'ssh-server-port-error' : undefined"
						/>
						<p v-if="form.errors.port" id="ssh-server-port-error" class="m-0 text-red">
							{{ form.errors.port }}
						</p>
					</div>
				</div>

				<div class="flex flex-col gap-2.5">
					<label for="ssh-server-username" class="m-0 text-lg font-semibold text-contrast">
						{{ formatMessage(commonMessages.usernameLabel) }}
					</label>
					<Input
						id="ssh-server-username"
						v-model="form.username.value"
						name="username"
						autocomplete="off"
						:disabled="form.submitting.value"
						:error="Boolean(form.errors.username)"
						:aria-describedby="form.errors.username ? 'ssh-server-username-error' : undefined"
					/>
					<p v-if="form.errors.username" id="ssh-server-username-error" class="m-0 text-red">
						{{ form.errors.username }}
					</p>
				</div>

				<div class="flex flex-col gap-2.5">
					<span class="text-lg font-semibold text-contrast">{{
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

				<div v-if="form.authMethod.value === 'password'" class="flex flex-col gap-2.5">
					<label for="ssh-server-password" class="m-0 text-lg font-semibold text-contrast">
						{{ formatMessage(commonMessages.passwordLabel) }}
					</label>
					<Input
						id="ssh-server-password"
						v-model="form.password.value"
						type="password"
						name="password"
						autocomplete="new-password"
						:placeholder="
							form.server.value?.has_secret && form.server.value.auth_method === 'password'
								? formatMessage(messages.savedSecretPlaceholder)
								: undefined
						"
						:disabled="form.submitting.value"
						:error="Boolean(form.errors.password)"
						:aria-describedby="form.errors.password ? 'ssh-server-password-error' : undefined"
					/>
					<p v-if="form.errors.password" id="ssh-server-password-error" class="m-0 text-red">
						{{ form.errors.password }}
					</p>
					<p class="m-0">{{ formatMessage(messages.secretStorageNote) }}</p>
				</div>

				<template v-else>
					<div class="flex flex-col gap-2.5">
						<label for="ssh-server-key-path" class="m-0 text-lg font-semibold text-contrast">
							{{ formatMessage(messages.authKeyFile) }}
						</label>
						<div class="flex items-center gap-2">
							<Input
								id="ssh-server-key-path"
								v-model="form.keyPath.value"
								name="private-key-path"
								autocomplete="off"
								wrapper-class="min-w-0 flex-1"
								:placeholder="formatMessage(messages.keyFilePlaceholder)"
								:disabled="form.submitting.value"
								:error="Boolean(form.errors.keyPath)"
								:aria-describedby="form.errors.keyPath ? 'ssh-server-key-path-error' : undefined"
							/>
							<Button :disabled="form.submitting.value" @click="form.chooseKeyFile">
								<FolderOpenIcon aria-hidden="true" />
								{{ formatMessage(messages.chooseFile) }}
							</Button>
						</div>
						<p v-if="form.errors.keyPath" id="ssh-server-key-path-error" class="m-0 text-red">
							{{ form.errors.keyPath }}
						</p>
					</div>
					<div class="flex flex-col gap-2.5">
						<label for="ssh-server-passphrase" class="m-0 text-lg font-semibold text-contrast">
							{{ formatMessage(messages.passphraseLabel) }}
						</label>
						<Input
							id="ssh-server-passphrase"
							v-model="form.passphrase.value"
							type="password"
							name="passphrase"
							autocomplete="new-password"
							:placeholder="
								form.hasSavedPassphrase.value && !form.clearPassphrase.value
									? formatMessage(messages.savedSecretPlaceholder)
									: formatMessage(messages.passphrasePlaceholder)
							"
							:disabled="form.submitting.value"
						/>
						<Checkbox
							v-if="form.hasSavedPassphrase.value"
							v-model="form.clearPassphrase.value"
							:label="formatMessage(messages.removeSavedPassphrase)"
							:disabled="form.submitting.value || form.passphrase.value.length > 0"
						/>
						<p class="m-0">{{ formatMessage(messages.secretStorageNote) }}</p>
					</div>
				</template>
			</div>
		</div>

		<div class="flex flex-col gap-2.5">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<div class="flex min-w-0 flex-col">
					<span class="text-lg font-semibold text-contrast">{{
						formatMessage(messages.hostKeyLabel)
					}}</span>
					<span v-if="form.trustedFingerprint.value" class="break-all">
						{{
							formatMessage(messages.hostKeyTrusted, { fingerprint: form.trustedFingerprint.value })
						}}
					</span>
					<span v-else>{{ formatMessage(messages.hostKeyNotTrusted) }}</span>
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
	chooseFile: { id: 'app.ssh-servers.connection.choose-file', defaultMessage: 'Browse' },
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
