import { defineMessages } from '#ui/composables/i18n'

export const serverListEmptyMessages = defineMessages({
	learnMoreLink: {
		id: 'servers.list-empty.learn-more-link',
		defaultMessage: 'Learn more',
	},
	alreadyHaveServerLabel: {
		id: 'servers.list-empty.already-have-server-label',
		defaultMessage: 'Already have a server?',
	},
	signInButton: {
		id: 'servers.list-empty.sign-in-button',
		defaultMessage: 'Sign in to Modrinth',
	},
})
