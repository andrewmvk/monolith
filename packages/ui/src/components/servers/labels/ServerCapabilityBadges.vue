<template>
	<span
		v-if="sftp || commands"
		v-tooltip="label"
		role="img"
		tabindex="0"
		:aria-label="label"
		class="inline-flex shrink-0 items-center -space-x-2"
	>
		<span v-if="sftp" :class="chipClass">
			<FolderOpenIcon class="size-4" aria-hidden="true" />
		</span>
		<span v-if="commands" :class="chipClass">
			<TerminalSquareIcon class="size-4" aria-hidden="true" />
		</span>
	</span>
</template>

<script setup lang="ts">
import { FolderOpenIcon, TerminalSquareIcon } from '@modrinth/assets'

/**
 * Small overlapping icons for what a self-hosted server can do: a folder for file access over
 * SFTP and a terminal for running commands. An icon is only shown for a capability that is
 * available, and nothing is shown when neither is.
 */
defineProps<{
	sftp?: boolean
	commands?: boolean
	/** Describes both capabilities. Used for the tooltip and for screen readers. */
	label: string
}>()

const chipClass =
	'flex size-[1.625rem] items-center justify-center rounded-full border border-solid border-surface-5 bg-button-bg text-secondary'
</script>
