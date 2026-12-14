<template>
	<div
		ref="dropdown"
		tabindex="0"
		role="combobox"
		:aria-expanded="dropdownVisible"
		class="animated-dropdown"
		@focus="onFocus"
		@blur="onBlur"
		@focusout="onBlur"
		@mousedown.prevent
		@keydown.enter.prevent="toggleDropdown"
		@keydown.up.prevent="focusPreviousOption"
		@keydown.down.prevent="focusNextOptionOrOpen"
	>
		<div
			class="selected"
			:class="{
				disabled: disabled,
				'render-down': dropdownVisible && !renderUp && !disabled,
				'render-up': dropdownVisible && renderUp && !disabled,
			}"
			@click="toggleDropdown"
		>
			<div>
				<slot :selected="selectedOption">
					<span>
						{{ selectedOption }}
					</span>
				</slot>
			</div>
			<DropdownIcon class="arrow" :class="{ rotate: dropdownVisible }" />
		</div>
		<div class="options-wrapper" :class="{ down: !renderUp, up: renderUp }">
			<transition name="options">
				<div
					v-show="dropdownVisible"
					class="options"
					role="listbox"
					:class="{ down: !renderUp, up: renderUp }"
				>
					<div
						v-for="(option, index) in options"
						:key="index"
						ref="optionElements"
						tabindex="-1"
						role="option"
						:class="{ 'selected-option': selectedValue === option }"
						:aria-selected="selectedValue === option"
						class="option"
						@click="selectOption(option, index)"
						@keydown.space.prevent="selectOption(option, index)"
					>
						<input
							:id="`${name}-${index}`"
							v-model="radioValue"
							type="radio"
							:value="option"
							:name="name"
						/>
						<label :for="`${name}-${index}`">{{ getOptionLabel(option) }}</label>
					</div>
				</div>
			</transition>
		</div>
	</div>
</template>

<script setup>
import { DropdownIcon } from '@modrinth/assets'
import { computed, ref, watch } from 'vue'

import { dismissTooltip } from '../../providers/tooltip'

const props = defineProps({
	options: {
		type: Array,
		required: true,
	},
	name: {
		type: String,
		required: true,
	},
	defaultValue: {
		type: [String, Number, Object],
		default: null,
	},
	placeholder: {
		type: [String, Number],
		default: null,
	},
	modelValue: {
		type: [String, Number, Object],
		default: null,
	},
	renderUp: {
		type: Boolean,
		default: false,
	},
	disabled: {
		type: Boolean,
		default: false,
	},
	displayName: {
		type: Function,
		default: undefined,
	},
	maxVisibleOptions: {
		type: Number,
		default: undefined,
	},
})

function getOptionLabel(option) {
	return props.displayName?.(option) ?? option
}

const emit = defineEmits(['input', 'change', 'update:modelValue'])

const dropdownVisible = ref(false)
const selectedValue = ref(props.modelValue || props.defaultValue)
const focusedOptionIndex = ref(null)
const dropdown = ref(null)
const optionElements = ref(null)

const selectedOption = computed(() => {
	return getOptionLabel(selectedValue.value) ?? props.placeholder ?? 'Select an option'
})

const radioValue = computed({
	get() {
		return props.modelValue || selectedValue.value
	},
	set(newValue) {
		emit('update:modelValue', newValue)
		selectedValue.value = newValue
	},
})

watch(
	() => props.modelValue,
	(newValue) => {
		selectedValue.value = newValue
	},
)

const toggleDropdown = () => {
	if (!props.disabled) {
		if (!dropdownVisible.value) {
			dismissTooltip()
		}
		dropdownVisible.value = !dropdownVisible.value
		dropdown.value.focus()
	}
}

const selectOption = (option, index) => {
	radioValue.value = option
	emit('change', { option, index })
	dropdownVisible.value = false
}

const onFocus = () => {
	if (!props.disabled) {
		focusedOptionIndex.value = props.options.findIndex((option) => option === selectedValue.value)
		if (!dropdownVisible.value) {
			dismissTooltip()
		}
		dropdownVisible.value = true
	}
}

const onBlur = (event) => {
	if (!isChildOfDropdown(event.relatedTarget)) {
		dropdownVisible.value = false
	}
}

const focusPreviousOption = () => {
	if (!props.disabled) {
		if (!dropdownVisible.value) {
			toggleDropdown()
		}
		focusedOptionIndex.value =
			(focusedOptionIndex.value + props.options.length - 1) % props.options.length
		optionElements.value[focusedOptionIndex.value].focus()
	}
}

const focusNextOptionOrOpen = () => {
	if (!props.disabled) {
		if (!dropdownVisible.value) {
			toggleDropdown()
		}
		focusedOptionIndex.value = (focusedOptionIndex.value + 1) % props.options.length
		optionElements.value[focusedOptionIndex.value].focus()
	}
}

const isChildOfDropdown = (element) => {
	let currentNode = element
	while (currentNode) {
		if (currentNode === dropdown.value) {
			return true
		}
		currentNode = currentNode.parentNode
	}
	return false
}
</script>

<style lang="scss" scoped>
.animated-dropdown {
	--field-bg: var(--surface-4);
	--field-bg-hover: var(--surface-3);
	--panel-bg: var(--surface-3);
	--panel-bg-hover: var(--surface-4);

	width: 20rem;
	height: 36px;
	position: relative;
	display: inline-block;

	&:focus {
		outline: 0;
	}

	&:focus-visible .selected {
		box-shadow: 0 0 0 2px var(--color-brand-shadow);
	}

	.selected {
		height: 100%;
		width: 100%;

		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: var(--gap-sm) var(--gap-md);
		background-color: var(--field-bg);
		color: var(--color-contrast);
		font-weight: 500;
		gap: var(--gap-md);
		cursor: pointer;
		user-select: none;
		border-radius: var(--radius-md);

		transition: 0.05s;

		&:hover:not(.disabled) {
			background-color: var(--field-bg-hover);
		}

		&:not(.render-down):not(.render-up) {
			transition-delay: 0.2s;
		}

		&.disabled {
			cursor: not-allowed;
			filter: grayscale(50%);
			opacity: 0.5;
		}

		&.render-up {
			border-radius: 0 0 var(--radius-md) var(--radius-md);
		}

		&.render-down {
			border-radius: var(--radius-md) var(--radius-md) 0 0;
		}

		.arrow {
			transition: transform 0.2s ease;

			&.rotate {
				transform: rotate(180deg);
			}
		}
	}

	.options {
		z-index: 100005;
		max-height: v-bind('maxVisibleOptions ? `calc(${maxVisibleOptions} * 3rem)` : "18.75rem"');
		overflow-y: auto;
		background-color: var(--panel-bg);
		box-shadow: var(--shadow-floating);

		.option {
			background-color: var(--panel-bg);
			color: var(--color-contrast);
			display: flex;
			align-items: center;
			padding: var(--gap-sm) var(--gap-md);
			cursor: pointer;
			user-select: none;

			> label {
				cursor: pointer;
			}

			&:hover,
			&:focus {
				outline: 0;
				background-color: var(--panel-bg-hover);
			}

			&.selected-option {
				background-color: var(--color-brand-soft);
				color: var(--color-brand-soft-ink);
				font-weight: 500;
			}

			input {
				display: none;
			}
		}
	}
}

:global(.dark-mode) .animated-dropdown {
	--field-bg: var(--surface-3);
	--field-bg-hover: var(--surface-4);
}

.options-enter-active,
.options-leave-active {
	transition: transform 0.2s ease;
}

.options-enter-from,
.options-leave-to {
	// this is not 100% due to a safari bug
	&.up {
		transform: translateY(99.999%);
	}

	&.down {
		transform: translateY(-99.999%);
	}
}

.options-enter-to,
.options-leave-from {
	&.up {
		transform: translateY(0%);
	}
}

.options-wrapper {
	position: absolute;
	width: 100%;
	overflow: auto;
	z-index: 100005;

	&.up {
		top: 0;
		transform: translateY(-99.999%);
		border-radius: var(--radius-md) var(--radius-md) 0 0;
	}

	&.down {
		border-radius: 0 0 var(--radius-md) var(--radius-md);
	}
}
</style>
