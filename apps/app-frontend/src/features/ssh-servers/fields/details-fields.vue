<template>
	<div class="flex flex-col gap-6">
		<div class="flex flex-col gap-2.5">
			<label for="ssh-server-name" class="m-0 text-lg font-semibold text-contrast">
				{{ formatMessage(messages.nameLabel) }}
			</label>
			<Input
				id="ssh-server-name"
				v-model="form.name.value"
				name="name"
				autocomplete="off"
				:maxlength="64"
				:placeholder="formatMessage(messages.namePlaceholder)"
				:disabled="form.submitting.value"
				:error="Boolean(form.errors.name)"
				:aria-describedby="form.errors.name ? 'ssh-server-name-error' : undefined"
			/>
			<p v-if="form.errors.name" id="ssh-server-name-error" class="m-0 text-red">
				{{ form.errors.name }}
			</p>
		</div>

		<div class="flex flex-col gap-2.5">
			<label for="ssh-server-join-address" class="m-0 text-lg font-semibold text-contrast">
				{{ formatMessage(messages.joinAddressLabel) }}
			</label>
			<Input
				id="ssh-server-join-address"
				v-model="form.joinAddress.value"
				name="join-address"
				autocomplete="off"
				:placeholder="formatMessage(messages.joinAddressPlaceholder)"
				:disabled="form.submitting.value"
				:error="Boolean(form.errors.joinAddress)"
				:aria-describedby="
					form.errors.joinAddress
						? 'ssh-server-join-address-error ssh-server-join-address-help'
						: 'ssh-server-join-address-help'
				"
			/>
			<p v-if="form.errors.joinAddress" id="ssh-server-join-address-error" class="m-0 text-red">
				{{ form.errors.joinAddress }}
			</p>
			<p id="ssh-server-join-address-help" class="m-0">
				{{ formatMessage(messages.joinAddressHelp) }}
			</p>
		</div>

		<div class="flex flex-col gap-2.5">
			<label for="ssh-server-root" class="m-0 text-lg font-semibold text-contrast">
				{{ formatMessage(messages.remoteRootLabel) }}
			</label>
			<Input
				id="ssh-server-root"
				v-model="form.remoteRoot.value"
				name="remote-root"
				autocomplete="off"
				placeholder="/"
				:disabled="form.submitting.value"
				:error="Boolean(form.errors.remoteRoot)"
				:aria-describedby="
					form.errors.remoteRoot
						? 'ssh-server-root-error ssh-server-root-help'
						: 'ssh-server-root-help'
				"
			/>
			<p v-if="form.errors.remoteRoot" id="ssh-server-root-error" class="m-0 text-red">
				{{ form.errors.remoteRoot }}
			</p>
			<p id="ssh-server-root-help" class="m-0">
				{{ formatMessage(messages.remoteRootHelp) }}
			</p>
		</div>
	</div>
</template>

<script setup lang="ts">
import { defineMessages, Input, useVIntl } from '@modrinth/ui'

import { injectSshServerForm } from '../server-form'

const { formatMessage } = useVIntl()
const form = injectSshServerForm()

const messages = defineMessages({
	nameLabel: { id: 'app.ssh-servers.fields.name-label', defaultMessage: 'Server name' },
	namePlaceholder: {
		id: 'app.ssh-servers.fields.name-placeholder',
		defaultMessage: 'My survival server',
	},
	joinAddressLabel: {
		id: 'app.ssh-servers.fields.join-address-label',
		defaultMessage: 'Server address',
	},
	joinAddressPlaceholder: {
		id: 'app.ssh-servers.fields.join-address-placeholder',
		defaultMessage: 'play.example.com',
	},
	joinAddressHelp: {
		id: 'app.ssh-servers.fields.join-address-help',
		defaultMessage:
			'The address players type in Minecraft to join, with the port if it is not 25565. It can differ from the SSH host.',
	},
	remoteRootLabel: {
		id: 'app.ssh-servers.fields.remote-root-label',
		defaultMessage: 'Server folder',
	},
	remoteRootHelp: {
		id: 'app.ssh-servers.fields.remote-root-help',
		defaultMessage:
			'The folder on the server that holds your Minecraft server files, for example /home/minecraft/server. Use / if your host already limits access to it.',
	},
})
</script>
