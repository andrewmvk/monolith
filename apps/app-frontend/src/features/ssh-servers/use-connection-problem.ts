import { type Ref, shallowRef, watch } from 'vue'

import type { SshEventError } from '@/platform/app-lib/ssh-console/types'

import { isSshConnectionProblem, toSshEventError } from './error-messages'

/**
 * The connection problem a page of a self-hosted server is showing. It is kept until the
 * connection is seen working again, not only while a request is failing: a query that has never
 * succeeded drops its error while it refetches, for example when the window regains focus, and the
 * page would show its normal content until the next failure.
 */
export function useConnectionProblem() {
	const problem = shallowRef<SshEventError | null>(null)

	/** Remembers the error if it means the server cannot be reached or used at all. */
	function report(error: unknown) {
		const eventError = toSshEventError(error)
		if (eventError && isSshConnectionProblem(error)) problem.value = eventError
	}

	/** Forgets the problem, once the connection has worked. */
	function clear() {
		problem.value = null
	}

	return { problem, report, clear }
}

/**
 * The connection problem of a page that loads its data with one query. It is reported when the
 * query fails, and forgotten once the query succeeds or the page shows another server.
 */
export function useQueryConnectionProblem(
	query: { error: Readonly<Ref<Error | null>>; isSuccess: Readonly<Ref<boolean>> },
	serverId: Ref<string>,
) {
	const connection = useConnectionProblem()
	watch(
		() => query.error.value,
		(error) => connection.report(error),
		{ immediate: true },
	)
	watch(
		() => query.isSuccess.value,
		(success) => {
			if (success) connection.clear()
		},
	)
	watch(serverId, () => connection.clear())
	return connection
}
