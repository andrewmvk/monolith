import type { Meta, StoryObj } from '@storybook/vue3-vite'

import ServerCapabilityBadges from '../../components/servers/labels/ServerCapabilityBadges.vue'

const meta = {
	title: 'Servers/ServerCapabilityBadges',
	component: ServerCapabilityBadges,
	parameters: {
		layout: 'centered',
	},
} satisfies Meta<typeof ServerCapabilityBadges>

export default meta
type Story = StoryObj<typeof meta>

export const Both: Story = {
	args: {
		sftp: true,
		commands: true,
		label: 'SFTP: available. Commands: available.',
	},
}

export const SftpOnly: Story = {
	args: {
		sftp: true,
		commands: false,
		label: 'SFTP: available. Commands: unavailable.',
	},
}

export const CommandsOnly: Story = {
	args: {
		sftp: false,
		commands: true,
		label: 'SFTP: unavailable. Commands: available.',
	},
}
