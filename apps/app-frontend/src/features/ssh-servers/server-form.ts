import { createContext, defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { computed, type MaybeRefOrGetter, reactive, ref, shallowRef, toValue, watch } from 'vue'

import { selectPrivateKeyFile, testSshConnection } from '@/platform/app-lib/ssh-servers/commands'
import type {
	SshAuthMethod,
	SshCapabilities,
	SshConnectionTest,
	SshSecretChange,
	SshServer,
	SshServerDraft,
} from '@/platform/app-lib/ssh-servers/types'

import { describeSshError, useSshFailureNotifier } from './error-messages'
import type { HostKeyPromptRequest } from './host-key-prompt.vue'
import { hostKeyPromptRequest } from './host-key-review'
import { useSshServerMutations } from './use-ssh-server-mutations'

const DEFAULT_SSH_PORT = 22

const messages = defineMessages({
	selectKeyTitle: {
		id: 'app.ssh-servers.form.select-key-title',
		defaultMessage: 'Select a private key',
	},
	nameRequired: {
		id: 'app.ssh-servers.form.error.name-required',
		defaultMessage: 'Enter a name.',
	},
	hostRequired: {
		id: 'app.ssh-servers.form.error.host-required',
		defaultMessage: 'Enter the server address.',
	},
	portInvalid: {
		id: 'app.ssh-servers.form.error.port-invalid',
		defaultMessage: 'Enter a port between 1 and 65535.',
	},
	usernameRequired: {
		id: 'app.ssh-servers.form.error.username-required',
		defaultMessage: 'Enter a username.',
	},
	passwordRequired: {
		id: 'app.ssh-servers.form.error.password-required',
		defaultMessage: 'Enter the password.',
	},
	keyFileRequired: {
		id: 'app.ssh-servers.form.error.key-file-required',
		defaultMessage: 'Choose a private key file.',
	},
	remoteRootInvalid: {
		id: 'app.ssh-servers.form.error.remote-root-invalid',
		defaultMessage: 'Enter an absolute path starting with /.',
	},
	joinAddressInvalid: {
		id: 'app.ssh-servers.form.error.join-address-invalid',
		defaultMessage: 'Enter an address without spaces or slashes, like mc.example.com:25565.',
	},
	testSuccessTitle: {
		id: 'app.ssh-servers.form.test-success-title',
		defaultMessage: 'Connection successful',
	},
	testNoSftpTitle: {
		id: 'app.ssh-servers.form.test-no-sftp-title',
		defaultMessage: 'Connected, but files are not available',
	},
	selectKeyFailedTitle: {
		id: 'app.ssh-servers.form.select-key-failed-title',
		defaultMessage: 'Could not choose the key file',
	},
	trustFailedTitle: {
		id: 'app.ssh-servers.form.trust-failed-title',
		defaultMessage: 'Could not trust the host key',
	},
	testFailedTitle: {
		id: 'app.ssh-servers.form.test-failed-title',
		defaultMessage: 'Connection failed',
	},
	saveFailedTitle: {
		id: 'app.ssh-servers.form.save-failed-title',
		defaultMessage: 'Could not save this server',
	},
	sftpStatus: {
		id: 'app.ssh-servers.form.sftp-status',
		defaultMessage:
			'File access (SFTP): {available, select, true {available} other {not available}}.',
	},
	execStatus: {
		id: 'app.ssh-servers.form.exec-status',
		defaultMessage:
			'Running commands: {available, select, true {available} other {not available}}.',
	},
	noSftp: {
		id: 'app.ssh-servers.form.no-sftp',
		defaultMessage: 'Monolith needs SFTP to manage this server.',
	},
})

type SshServerFormErrors = Partial<
	Record<
		'name' | 'host' | 'port' | 'username' | 'password' | 'keyPath' | 'remoteRoot' | 'joinAddress',
		string
	>
>

const emptyErrors = (): SshServerFormErrors => ({
	name: undefined,
	host: undefined,
	port: undefined,
	username: undefined,
	password: undefined,
	keyPath: undefined,
	remoteRoot: undefined,
	joinAddress: undefined,
})

const textOrNull = (value: string) => value.trim() || null

/**
 * The editable state of one SSH server, shared by the add form and the settings modal: field
 * values, validation, the connection test and saving. `server` is the saved server being edited,
 * or `undefined` when adding one.
 */
export function useSshServerForm(server: MaybeRefOrGetter<SshServer | undefined>) {
	const { formatMessage } = useVIntl()
	const { addNotification } = injectNotificationManager()
	const notifyFailure = useSshFailureNotifier()
	const { create, update, trustHostKey, refreshServers } = useSshServerMutations()

	const name = ref('')
	const joinAddress = ref('')
	const host = ref('')
	const port = ref<number | undefined>(DEFAULT_SSH_PORT)
	const username = ref('')
	const authMethod = ref<SshAuthMethod>('password')
	const password = ref('')
	const keyPath = ref('')
	const passphrase = ref('')
	const clearPassphrase = ref(false)
	const remoteRoot = ref('/')
	const trustedFingerprint = ref<string | null>(null)

	const errors = reactive<SshServerFormErrors>(emptyErrors())
	const submitting = ref(false)
	const testing = ref(false)
	const testResult = ref<Extract<SshConnectionTest, { status: 'success' }>>()
	const pendingHostKey = shallowRef<HostKeyPromptRequest>()

	const hasSavedPassphrase = computed(() => {
		const saved = toValue(server)
		return saved?.has_secret === true && saved.auth_method === 'key_file'
	})

	const isDirty = computed(() => {
		const saved = toValue(server)
		if (!saved) return true
		return (
			name.value.trim() !== saved.name ||
			textOrNull(joinAddress.value) !== saved.join_address ||
			host.value.trim() !== saved.host ||
			port.value !== saved.port ||
			username.value.trim() !== saved.username ||
			authMethod.value !== saved.auth_method ||
			(authMethod.value === 'key_file' ? textOrNull(keyPath.value) : null) !==
				saved.private_key_path ||
			password.value !== '' ||
			passphrase.value !== '' ||
			clearPassphrase.value ||
			trustedFingerprint.value !== saved.host_key_fingerprint ||
			remoteRoot.value.trim() !== saved.remote_root
		)
	})

	function clearTestFeedback() {
		testResult.value = undefined
	}

	/**
	 * Clears the messages of the previous validation. The connection test result is left alone: it
	 * is still valid and a save carries its capabilities to the server.
	 */
	function clearValidationFeedback() {
		Object.assign(errors, emptyErrors())
	}

	/** Fills the fields from the saved server, or with the defaults for a new one. */
	function load() {
		const saved = toValue(server)
		clearTestFeedback()
		clearValidationFeedback()
		name.value = saved?.name ?? ''
		joinAddress.value = saved?.join_address ?? ''
		host.value = saved?.host ?? ''
		port.value = saved?.port ?? DEFAULT_SSH_PORT
		username.value = saved?.username ?? ''
		authMethod.value = saved?.auth_method ?? 'password'
		password.value = ''
		keyPath.value = saved?.private_key_path ?? ''
		passphrase.value = ''
		clearPassphrase.value = false
		remoteRoot.value = saved?.remote_root ?? '/'
		trustedFingerprint.value = saved?.host_key_fingerprint ?? null
	}

	watch([host, port], () => {
		const saved = toValue(server)
		const unchanged = saved?.host === host.value.trim() && saved.port === port.value
		trustedFingerprint.value = unchanged ? saved.host_key_fingerprint : null
	})

	watch([host, port, username, authMethod, password, keyPath, passphrase], clearTestFeedback)

	watch(passphrase, (value) => {
		if (value) clearPassphrase.value = false
	})

	function secretChange(): SshSecretChange {
		const typed = authMethod.value === 'password' ? password.value : passphrase.value
		if (typed) return { type: 'set', value: typed }
		if (authMethod.value === 'key_file' && clearPassphrase.value) return { type: 'clear' }
		return { type: 'keep' }
	}

	function buildDraft(): SshServerDraft {
		const saved = toValue(server)
		return {
			name: name.value.trim(),
			host: host.value.trim(),
			port: port.value ?? 0,
			username: username.value.trim(),
			auth_method: authMethod.value,
			private_key_path: authMethod.value === 'key_file' ? textOrNull(keyPath.value) : null,
			secret: secretChange(),
			host_key_fingerprint: trustedFingerprint.value,
			remote_root: remoteRoot.value.trim(),
			capabilities: testResult.value?.capabilities ?? null,
			join_address: textOrNull(joinAddress.value),
			game_version: saved?.game_version ?? null,
			loader: saved?.loader ?? null,
			loader_version: saved?.loader_version ?? null,
		}
	}

	function validate(connectionOnly: boolean) {
		clearValidationFeedback()
		const draft = buildDraft()
		const saved = toValue(server)

		if (!draft.host) errors.host = formatMessage(messages.hostRequired)
		if (!Number.isInteger(draft.port) || draft.port < 1 || draft.port > 65535) {
			errors.port = formatMessage(messages.portInvalid)
		}
		if (!draft.username) errors.username = formatMessage(messages.usernameRequired)

		if (draft.auth_method === 'password') {
			const storedPassword = saved?.auth_method === 'password' && saved.has_secret
			if (draft.secret.type !== 'set' && !storedPassword) {
				errors.password = formatMessage(messages.passwordRequired)
			}
		} else if (!draft.private_key_path) {
			errors.keyPath = formatMessage(messages.keyFileRequired)
		}

		if (!connectionOnly) {
			if (!draft.name) errors.name = formatMessage(messages.nameRequired)
			if (!draft.remote_root.startsWith('/')) {
				errors.remoteRoot = formatMessage(messages.remoteRootInvalid)
			}
			if (draft.join_address && /[\s/]/.test(draft.join_address)) {
				errors.joinAddress = formatMessage(messages.joinAddressInvalid)
			}
		}
		return Object.values(errors).every((message) => !message)
	}

	async function chooseKeyFile() {
		try {
			const selected = await selectPrivateKeyFile(formatMessage(messages.selectKeyTitle))
			if (selected) keyPath.value = selected
		} catch (error) {
			notifyFailure(formatMessage(messages.selectKeyFailedTitle), error)
		}
	}

	function describeTest(capabilities: SshCapabilities) {
		const lines = [
			formatMessage(messages.sftpStatus, { available: String(capabilities.sftp) }),
			formatMessage(messages.execStatus, { available: String(capabilities.exec) }),
		]
		if (!capabilities.sftp) lines.push(formatMessage(messages.noSftp))
		return lines.join(' ')
	}

	/**
	 * Tests the fields as they are now, saved or not. A host key that is unknown or has changed
	 * sets `pendingHostKey`, so the user can be asked whether to trust it.
	 */
	async function runTest() {
		if (testing.value) return
		clearTestFeedback()
		if (!validate(true)) return
		testing.value = true
		try {
			const result = await testSshConnection(toValue(server)?.id ?? null, buildDraft())
			if (result.status === 'success') {
				testResult.value = result
				trustedFingerprint.value = result.host_key_fingerprint
				void refreshServers()
				addNotification({
					type: result.capabilities.sftp ? 'success' : 'warning',
					title: formatMessage(
						result.capabilities.sftp ? messages.testSuccessTitle : messages.testNoSftpTitle,
					),
					text: describeTest(result.capabilities),
				})
				return
			}
			pendingHostKey.value = hostKeyPromptRequest(
				host.value.trim(),
				port.value ?? DEFAULT_SSH_PORT,
				result,
			)
		} catch (error) {
			addNotification({
				type: 'error',
				title: formatMessage(messages.testFailedTitle),
				text: describeSshError(error, formatMessage),
			})
		} finally {
			testing.value = false
		}
	}

	/**
	 * Pins the host key the user accepted and tests again. When the saved server's own address is
	 * being tested, the key is stored right away rather than waiting for a save.
	 */
	async function trustFingerprint(fingerprint: string) {
		const saved = toValue(server)
		if (saved && saved.host === host.value.trim() && saved.port === port.value) {
			try {
				await trustHostKey.mutateAsync({ id: saved.id, fingerprint })
			} catch (error) {
				notifyFailure(formatMessage(messages.trustFailedTitle), error)
				return
			}
		}
		trustedFingerprint.value = fingerprint
		await runTest()
	}

	/** Saves the fields. Resolves to the saved server, or to `undefined` when saving failed. */
	async function submit(): Promise<SshServer | undefined> {
		if (submitting.value || !validate(false)) return undefined
		submitting.value = true
		const draft = buildDraft()
		const saved = toValue(server)
		try {
			return saved
				? await update.mutateAsync({ id: saved.id, draft })
				: await create.mutateAsync(draft)
		} catch (error) {
			addNotification({
				type: 'error',
				title: formatMessage(messages.saveFailedTitle),
				text: describeSshError(error, formatMessage),
			})
			return undefined
		} finally {
			submitting.value = false
		}
	}

	return {
		server: computed(() => toValue(server)),
		name,
		joinAddress,
		host,
		port,
		username,
		authMethod,
		password,
		keyPath,
		passphrase,
		clearPassphrase,
		remoteRoot,
		trustedFingerprint,
		errors,
		submitting,
		testing,
		pendingHostKey,
		hasSavedPassphrase,
		isDirty,
		load,
		chooseKeyFile,
		runTest,
		trustFingerprint,
		submit,
	}
}

type SshServerForm = ReturnType<typeof useSshServerForm>

export const [injectSshServerForm, provideSshServerForm] = createContext<SshServerForm>(
	['AddSshServerForm', 'SshServerSettingsModal'],
	'sshServerForm',
)
