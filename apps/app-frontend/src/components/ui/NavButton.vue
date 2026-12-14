<template>
	<component
		:is="isLink ? RouterLink : 'button'"
		:to="isLink ? to : undefined"
		v-bind="$attrs"
		:disabled="isLink ? undefined : disabled"
		:active-class="isLink && isSubpage ? '' : undefined"
		:class="{
			'router-link-active': isPrimary && isPrimary(route),
			'subpage-active': isSubpage && isSubpage(route),
			disabled: disabled,
		}"
		class="nav-button flex size-10 cursor-pointer items-center justify-center rounded-lg border-none bg-transparent text-xl text-primary transition-colors hover:bg-surface-3 hover:text-contrast focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-shadow disabled:cursor-not-allowed disabled:opacity-50"
		@click="onClick"
	>
		<slot />
	</component>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import type { RouteLocationNormalizedLoaded } from 'vue-router'
import { RouterLink, useRoute } from 'vue-router'

const route = useRoute()

type RouteFunction = (route: RouteLocationNormalizedLoaded) => boolean

const props = withDefaults(
	defineProps<{
		to: (() => void) | string
		isPrimary?: RouteFunction
		isSubpage?: RouteFunction
		highlightOverride?: boolean
		disabled?: boolean
	}>(),
	{
		disabled: false,
	},
)

const isLink = computed(() => typeof props.to === 'string')

function onClick() {
	if (typeof props.to === 'function') {
		props.to()
	}
}

defineOptions({
	inheritAttrs: false,
})
</script>

<style lang="scss" scoped>
.nav-button {
	position: relative;
}

.router-link-active {
	@apply bg-[--color-button-bg-selected] text-[--color-button-text-selected];

	&:hover {
		@apply bg-[--color-button-bg-selected] text-[--color-button-text-selected];
		filter: brightness(var(--hover-brightness));
	}
}

.subpage-active {
	@apply bg-surface-3 text-contrast;
}
</style>
