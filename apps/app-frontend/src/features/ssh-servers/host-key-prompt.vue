<template>
	<NewModal
		ref="modal"
		:header="formatMessage(changed ? messages.changedHeader : messages.unknownHeader)"
		:fade="changed ? 'danger' : 'standard'"
		max-width="560px"
	>
		<div v-if="request" class="flex flex-col gap-4">
			<div v-if="changed" class="flex flex-col gap-1">
				<p class="m-0 font-semibold text-contrast">
					{{ formatMessage(messages.changedWarningHeader) }}
				</p>
				<p class="m-0">{{ formatMessage(messages.changedWarningBody) }}</p>
			</div>
			<p v-else class="m-0">
				{{
					formatMessage(messages.unknownDescription, {
						host: request.host,
						port: request.port,
					})
				}}
			</p>

			<div class="flex flex-col gap-3">
				<div v-if="changed" class="flex flex-col gap-1">
					<span class="font-semibold text-contrast">{{
						formatMessage(messages.trustedFingerprintLabel)
					}}</span>
					<CopyCode :text="request.expectedFingerprint ?? ''" class="max-w-full break-all" />
				</div>
				<div class="flex flex-col gap-1">
					<span class="font-semibold text-contrast">{{
						formatMessage(changed ? messages.presentedFingerprintLabel : messages.fingerprintLabel)
					}}</span>
					<CopyCode :text="request.fingerprint" class="max-w-full break-all" />
				</div>
			</div>

			<p class="m-0">
				{{ formatMessage(changed ? messages.changedAdvice : messages.unknownAdvice) }}
			</p>
		</div>
		<template #actions>
			<div class="flex justify-end gap-2">
				<Button type="outlined" @click="modal?.hide()">
					<XIcon aria-hidden="true" />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button type="colored" :color="changed ? 'red' : 'brand'" @click="trust">
					<ShieldCheckIcon aria-hidden="true" />
					{{ formatMessage(changed ? messages.trustNewKey : messages.trustKey) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>

<script setup lang="ts">
import { ShieldCheckIcon, XIcon } from '@modrinth/assets'
import { Button, commonMessages, CopyCode, defineMessages, NewModal, useVIntl } from '@modrinth/ui'
import { computed, ref } from 'vue'

export interface HostKeyPromptRequest {
	host: string
	port: number
	fingerprint: string
	/** Set when the server's key changed: the fingerprint that was trusted before. */
	expectedFingerprint?: string
}

const emit = defineEmits<{
	trust: [fingerprint: string]
}>()

const { formatMessage } = useVIntl()

const messages = defineMessages({
	unknownHeader: {
		id: 'app.ssh-servers.host-key.unknown.header',
		defaultMessage: 'Trust this server?',
	},
	unknownDescription: {
		id: 'app.ssh-servers.host-key.unknown.description',
		defaultMessage:
			'You have not connected to {host}:{port} before, so its identity cannot be checked yet. Monolith will remember the key below and refuse to connect if it ever changes.',
	},
	unknownAdvice: {
		id: 'app.ssh-servers.host-key.unknown.advice',
		defaultMessage:
			'Compare the fingerprint with the one your hosting provider shows, or run "ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub" on the server. Only trust it if they match.',
	},
	changedHeader: {
		id: 'app.ssh-servers.host-key.changed.header',
		defaultMessage: 'Host key changed',
	},
	changedWarningHeader: {
		id: 'app.ssh-servers.host-key.changed.warning-header',
		defaultMessage: 'This server is not the one you trusted before',
	},
	changedWarningBody: {
		id: 'app.ssh-servers.host-key.changed.warning-body',
		defaultMessage:
			'The key this server presented does not match the saved one. The server may have been reinstalled, but someone could also be intercepting the connection to steal your password or key.',
	},
	changedAdvice: {
		id: 'app.ssh-servers.host-key.changed.advice',
		defaultMessage:
			'Only trust the new key if you know why it changed, and have checked the new fingerprint with your hosting provider or on the server.',
	},
	fingerprintLabel: {
		id: 'app.ssh-servers.host-key.fingerprint-label',
		defaultMessage: 'SHA256 fingerprint',
	},
	trustedFingerprintLabel: {
		id: 'app.ssh-servers.host-key.trusted-fingerprint-label',
		defaultMessage: 'Previously trusted fingerprint',
	},
	presentedFingerprintLabel: {
		id: 'app.ssh-servers.host-key.presented-fingerprint-label',
		defaultMessage: 'New fingerprint presented by the server',
	},
	trustKey: {
		id: 'app.ssh-servers.host-key.trust',
		defaultMessage: 'Trust and continue',
	},
	trustNewKey: {
		id: 'app.ssh-servers.host-key.trust-new',
		defaultMessage: 'Trust the new key',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const request = ref<HostKeyPromptRequest>()
const changed = computed(() => request.value?.expectedFingerprint !== undefined)

function show(next: HostKeyPromptRequest) {
	request.value = next
	modal.value?.show()
}

function trust() {
	if (!request.value) return
	emit('trust', request.value.fingerprint)
	modal.value?.hide()
}

defineExpose({ show })
</script>
