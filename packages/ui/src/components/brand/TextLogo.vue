<template>
	<span class="monolith-logo" role="img" aria-label="monolith">
		<img
			v-if="!hideMark"
			:src="MonolithMarkUrl"
			alt=""
			class="monolith-logo__mark"
			draggable="false"
		/>
		<span v-if="!hideWord" class="monolith-logo__word" aria-hidden="true">monolith</span>
	</span>
</template>

<script setup lang="ts">
import { MonolithMarkUrl } from '@modrinth/assets'

defineProps<{
	hideMark?: boolean
	hideWord?: boolean
}>()
</script>

<style scoped>
.monolith-logo {
	display: inline-flex;
	align-items: center;
	gap: 0.5em;
	font-size: 1.125rem;
	line-height: 1;
	user-select: none;
}

.monolith-logo__mark {
	height: 1.75em;
	width: 1.75em;
	object-fit: contain;
	pointer-events: none;
}

.monolith-logo__word {
	font-family: var(--font-display);
	font-weight: 700;
	letter-spacing: -0.02em;
	padding-bottom: 0.1em;
	background-image: var(--wordmark-gradient);
	-webkit-background-clip: text;
	background-clip: text;
	-webkit-text-fill-color: transparent;
	color: transparent;
}
</style>
