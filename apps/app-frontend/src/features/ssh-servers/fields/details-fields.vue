<template>
	<div class="flex flex-col gap-6">
		<FormField
			id="ssh-server-name"
			v-slot="{ input }"
			:label="formatMessage(messages.nameLabel)"
			:error="form.errors.name"
		>
			<Input
				v-model="form.name.value"
				v-bind="input"
				name="name"
				autocomplete="off"
				:maxlength="64"
				:placeholder="formatMessage(messages.namePlaceholder)"
			/>
		</FormField>

		<FormField
			id="ssh-server-join-address"
			v-slot="{ input }"
			:label="formatMessage(messages.joinAddressLabel)"
			:error="form.errors.joinAddress"
			:help="formatMessage(messages.joinAddressHelp)"
		>
			<Input
				v-model="form.joinAddress.value"
				v-bind="input"
				name="join-address"
				autocomplete="off"
				:placeholder="formatMessage(messages.joinAddressPlaceholder)"
			/>
		</FormField>

		<FormField
			id="ssh-server-root"
			v-slot="{ input }"
			:label="formatMessage(messages.remoteRootLabel)"
			:error="form.errors.remoteRoot"
			:help="formatMessage(messages.remoteRootHelp)"
		>
			<Input
				v-model="form.remoteRoot.value"
				v-bind="input"
				name="remote-root"
				autocomplete="off"
				placeholder="/"
			/>
		</FormField>
	</div>
</template>

<script setup lang="ts">
import { defineMessages, Input, useVIntl } from '@modrinth/ui'

import { injectSshServerForm } from '../server-form'
import FormField from './form-field.vue'

const { formatMessage } = useVIntl()
const form = injectSshServerForm()

const messages = defineMessages({
	nameLabel: {
		id: 'app.settings.synced-options.multiplayer-servers.name',
		defaultMessage: 'Server name',
	},
	namePlaceholder: {
		id: 'app.ssh-servers.fields.name-placeholder',
		defaultMessage: 'My survival server',
	},
	joinAddressLabel: {
		id: 'app.settings.synced-options.multiplayer-servers.address',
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
