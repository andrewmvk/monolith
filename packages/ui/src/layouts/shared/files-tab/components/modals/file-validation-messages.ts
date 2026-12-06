import { defineMessages } from '#ui/composables/i18n'

export const fileValidationMessages = defineMessages({
	nameLabel: {
		id: 'files.validation.name-label',
		defaultMessage: 'Name',
	},
	nameRequired: {
		id: 'files.validation.name-required',
		defaultMessage: 'Name is required.',
	},
	nameHasSlash: {
		id: 'files.validation.name-has-slash',
		defaultMessage: 'Name cannot contain a slash.',
	},
	nameReserved: {
		id: 'files.validation.name-reserved',
		defaultMessage: '"." and ".." cannot be used as names.',
	},
	nameInvalid: {
		id: 'files.validation.name-invalid',
		defaultMessage: 'This name is not valid.',
	},
	nameExists: {
		id: 'files.validation.name-exists',
		defaultMessage: 'A file or folder named "{name}" already exists here.',
	},
})
