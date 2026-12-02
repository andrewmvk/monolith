ALTER TABLE ssh_servers ADD COLUMN invite_id TEXT NULL;
ALTER TABLE ssh_servers ADD COLUMN published_revision INTEGER NULL;
ALTER TABLE ssh_servers ADD COLUMN publish_key BLOB NULL;
ALTER TABLE ssh_servers ADD COLUMN service_synced_at INTEGER NULL;
ALTER TABLE ssh_servers ADD COLUMN config_bundle TEXT NULL;

CREATE TABLE server_invites (
	invite_id TEXT NOT NULL PRIMARY KEY,
	instance_id TEXT NOT NULL UNIQUE,
	server_name TEXT NOT NULL,
	address TEXT NOT NULL,
	service_id TEXT NULL,
	service_key TEXT NULL,
	revision INTEGER NOT NULL DEFAULT 0,
	auto_update INTEGER NOT NULL DEFAULT 0,
	last_checked INTEGER NULL,
	installed TEXT NOT NULL DEFAULT '{}',
	config_state TEXT NOT NULL DEFAULT '{}',
	created INTEGER NOT NULL
);
