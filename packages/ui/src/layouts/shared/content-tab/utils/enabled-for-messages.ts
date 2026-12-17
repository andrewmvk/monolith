import { defineMessages } from '#ui/composables/i18n'

export const enabledForMessages = defineMessages({
	resourcePackLock: {
		id: 'hosting.content.enabled-for.resource-pack-lock',
		defaultMessage: 'Resource packs can only be enabled for players.',
	},
	shaderLock: {
		id: 'hosting.content.enabled-for.shader-lock',
		defaultMessage: 'Shaders can only be enabled for players.',
	},
	unknownEnvironment: {
		id: 'hosting.content.enabled-for.compatibility-unknown-warning',
		defaultMessage:
			"We couldn't determine whether this content works on the server, for players, or both.",
	},
	clientOnlyEnabledForServer: {
		id: 'hosting.content.enabled-for.client-only-on-server-warning',
		defaultMessage:
			'This client-only content is enabled on the server and may prevent the server from starting.',
	},
	singleplayerOnlyEnabledForServer: {
		id: 'hosting.content.enabled-for.singleplayer-only-on-server-warning',
		defaultMessage:
			'This singleplayer-only content is enabled on the server and may prevent the server from starting.',
	},
	serverOnlyEnabledForPlayers: {
		id: 'hosting.content.enabled-for.server-only-for-players-warning',
		defaultMessage:
			'This server-only content is included for players and may cause issues when they launch the game.',
	},
})
