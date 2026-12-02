export type SshTerminalEvent = { type: 'output'; data: string } | { type: 'closed' }
