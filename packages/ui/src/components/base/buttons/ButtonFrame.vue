<script setup lang="ts">
import type { Component, CSSProperties } from 'vue'
import { computed, ref } from 'vue'

import type {
	ButtonColor,
	ButtonInteraction,
	ButtonNativeType,
	ButtonSize,
	ButtonType,
} from './types'

const baseClasses = [
	'relative inline-flex min-w-0 shrink-0 items-center justify-center',
	'whitespace-nowrap border-0 no-underline',
	'touch-manipulation cursor-pointer select-none transition-[background-color,color,box-shadow,filter,opacity,transform] duration-150 ease-out',
	'enabled:active:scale-[0.98]',
	'[&:not(:disabled):not([aria-disabled=true]):hover]:brightness-[--hover-brightness]',
	'focus-visible:outline-none [&:not(:disabled):not([aria-disabled=true]):focus-visible]:ring-2 [&:not(:disabled):not([aria-disabled=true]):focus-visible]:ring-brand-shadow',
	'disabled:cursor-not-allowed disabled:opacity-50',
	'[&[aria-disabled=true]]:cursor-not-allowed [&[aria-disabled=true]]:opacity-50',
].join(' ')

const sizeClasses: Record<ButtonSize, string> = {
	xs: 'h-7 gap-1 rounded-md px-2 text-xs font-medium leading-4 [&>svg]:size-3.5 [&>svg]:min-h-3.5 [&>svg]:min-w-3.5 [&>svg]:shrink-0',
	sm: 'h-8 gap-1.5 rounded-lg px-2.5 text-sm font-medium leading-5 [&>svg]:size-4 [&>svg]:min-h-4 [&>svg]:min-w-4 [&>svg]:shrink-0',
	md: 'h-9 gap-1.5 rounded-lg px-3 text-sm font-medium leading-5 [&>svg]:size-[18px] [&>svg]:min-h-[18px] [&>svg]:min-w-[18px] [&>svg]:shrink-0',
	lg: 'h-10 gap-2 rounded-lg px-4 text-base font-medium leading-5 [&>svg]:size-5 [&>svg]:min-h-5 [&>svg]:min-w-5 [&>svg]:shrink-0',
	xl: 'h-12 gap-2 rounded-xl px-6 text-base font-semibold leading-5 [&>svg]:size-5 [&>svg]:min-h-5 [&>svg]:min-w-5 [&>svg]:shrink-0',
}

const iconOnlySizeClasses: Record<ButtonSize, string> = {
	xs: 'w-7 !px-0',
	sm: 'w-8 !px-0',
	md: 'w-9 !px-0',
	lg: 'w-10 !px-0',
	xl: 'w-12 !px-0',
}

const typeClasses: Record<ButtonType, string> = {
	base: 'button-frame--base text-contrast [&>svg]:text-primary',
	colored: 'button-frame--colored bg-[--button-color] text-[--button-ink] [&>svg]:text-inherit',
	'colored-text': 'button-frame--tonal text-[--button-text] [&>svg]:text-inherit',
	outlined:
		'button-frame--outlined bg-transparent text-[var(--button-text,var(--color-contrast))] [&>svg]:text-[var(--button-text,var(--color-base))]',
	quiet: 'button-frame--quiet bg-transparent [&>svg]:text-inherit',
}

const interactionClasses: Record<ButtonInteraction, string> = {
	surface:
		'[&:not(:disabled):not([aria-disabled=true]):hover]:bg-surface-3 [&:not(:disabled):not([aria-disabled=true]):focus-visible]:bg-surface-3',
	filled:
		'[&:not(:disabled):not([aria-disabled=true]):hover]:!bg-[--button-color] [&:not(:disabled):not([aria-disabled=true]):focus-visible]:!bg-[--button-color] [&:not(:disabled):not([aria-disabled=true]):hover]:!text-[--button-ink] [&:not(:disabled):not([aria-disabled=true]):focus-visible]:!text-[--button-ink]',
	none: '[&:not(:disabled):not([aria-disabled=true]):hover]:!brightness-100 [&:not(:disabled):not([aria-disabled=true]):focus-visible]:!brightness-100',
}

const colorVariables: Record<ButtonColor, { fill: string; ink: string; text: string }> = {
	brand: {
		fill: 'var(--color-brand)',
		ink: 'var(--color-brand-ink)',
		text: 'var(--color-brand-strong)',
	},
	teal: {
		fill: 'var(--color-secondary-fill)',
		ink: 'var(--color-secondary-ink)',
		text: 'var(--color-secondary-soft-ink)',
	},
	red: { fill: 'var(--color-red)', ink: 'var(--color-accent-contrast)', text: 'var(--color-red)' },
	orange: {
		fill: 'var(--color-orange)',
		ink: 'var(--color-accent-contrast)',
		text: 'var(--color-orange)',
	},
	green: {
		fill: 'var(--color-green)',
		ink: 'var(--color-accent-contrast)',
		text: 'var(--color-green)',
	},
	blue: {
		fill: 'var(--color-blue)',
		ink: 'var(--color-accent-contrast)',
		text: 'var(--color-blue)',
	},
	purple: {
		fill: 'var(--color-purple)',
		ink: 'var(--color-accent-contrast)',
		text: 'var(--color-purple)',
	},
	medal_promotion: {
		fill: 'var(--medal-promotion-text-orange, var(--color-orange))',
		ink: 'var(--color-accent-contrast)',
		text: 'var(--medal-promotion-text-orange, var(--color-orange))',
	},
}

const props = withDefaults(
	defineProps<{
		as: string | Component
		type?: ButtonType
		color?: ButtonColor
		size?: ButtonSize
		interaction?: ButtonInteraction
		iconOnly?: boolean
		circular?: boolean
		nativeType?: ButtonNativeType
	}>(),
	{
		type: 'base',
		size: 'md',
		interaction: 'surface',
		iconOnly: false,
		circular: false,
		nativeType: undefined,
	},
)

const element = ref<HTMLElement | null>(null)
const classes = computed(() => [
	baseClasses,
	typeClasses[props.type],
	props.type === 'quiet' ? interactionClasses[props.interaction] : '',
	sizeClasses[props.size],
	props.iconOnly ? iconOnlySizeClasses[props.size] : '',
	props.circular ? '!rounded-full' : '',
])
const style = computed((): CSSProperties | undefined => {
	if ((props.type === 'outlined' || props.type === 'quiet') && !props.color) return undefined
	if (
		props.type !== 'colored' &&
		props.type !== 'colored-text' &&
		props.type !== 'outlined' &&
		props.type !== 'quiet'
	)
		return undefined

	const variables = colorVariables[props.color ?? 'brand']
	return {
		'--button-color': variables.fill,
		'--button-ink': variables.ink,
		'--button-text': variables.text,
	} as CSSProperties
})

defineExpose({ element })
</script>

<template>
	<component
		:is="as"
		ref="element"
		data-button
		:type="props.nativeType"
		:class="classes"
		:style="style"
	>
		<slot />
	</component>
</template>

<style scoped>
.button-frame--base {
	background-color: var(--surface-4);
	box-shadow: var(--shadow-button);
}

:global(.dark-mode) .button-frame--base {
	background-color: var(--surface-3);
	box-shadow: none;
}

.button-frame--base:not(:disabled):not([aria-disabled='true']):hover {
	background-color: var(--surface-2);
	filter: none;
}

:global(.dark-mode) .button-frame--base:not(:disabled):not([aria-disabled='true']):hover {
	background-color: var(--surface-4);
}

.button-frame--tonal {
	background-color: color-mix(in oklab, var(--button-color) 14%, transparent);
}

.button-frame--tonal:not(:disabled):not([aria-disabled='true']):hover {
	background-color: color-mix(in oklab, var(--button-color) 22%, transparent);
	filter: none;
}

.button-frame--outlined {
	box-shadow: inset 0 0 0 1px
		color-mix(in oklab, var(--button-color, var(--surface-5)) 45%, transparent);
}

.button-frame--outlined:not(:disabled):not([aria-disabled='true']):hover {
	background-color: color-mix(in oklab, var(--button-color, var(--color-base)) 8%, transparent);
	filter: none;
}

.button-frame--quiet {
	color: var(--button-text, var(--color-base));
}
</style>
