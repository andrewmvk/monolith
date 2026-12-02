CREATE TABLE modpack_histories (
	id TEXT NOT NULL PRIMARY KEY,
	ssh_server_id TEXT NULL REFERENCES ssh_servers(id) ON DELETE CASCADE,
	instance_id TEXT NULL REFERENCES instances(id) ON DELETE CASCADE,
	source TEXT NOT NULL CHECK (source IN ('modrinth', 'curseforge', 'file')),
	project_id TEXT NULL,
	pack_name TEXT NOT NULL,
	active INTEGER NOT NULL DEFAULT 1,
	update_mode TEXT NOT NULL DEFAULT 'manual' CHECK (update_mode IN ('manual', 'automatic')),
	version_key TEXT NULL,
	version_label TEXT NULL,
	game_version TEXT NULL,
	loader TEXT NULL,
	loader_version TEXT NULL,
	baseline_complete INTEGER NOT NULL DEFAULT 1,
	created INTEGER NOT NULL,
	modified INTEGER NOT NULL,
	deactivated INTEGER NULL,
	CHECK ((ssh_server_id IS NULL) <> (instance_id IS NULL))
);

CREATE UNIQUE INDEX modpack_histories_active_server
	ON modpack_histories (ssh_server_id) WHERE active = 1 AND ssh_server_id IS NOT NULL;
CREATE UNIQUE INDEX modpack_histories_active_instance
	ON modpack_histories (instance_id) WHERE active = 1 AND instance_id IS NOT NULL;
CREATE INDEX modpack_histories_server ON modpack_histories (ssh_server_id);
CREATE INDEX modpack_histories_instance ON modpack_histories (instance_id);

CREATE TABLE modpack_baseline_items (
	history_id TEXT NOT NULL REFERENCES modpack_histories(id) ON DELETE CASCADE,
	path TEXT NOT NULL,
	item_kind TEXT NOT NULL CHECK (item_kind IN ('content', 'file')),
	data TEXT NOT NULL,
	text BLOB NULL,
	PRIMARY KEY (history_id, path)
);

CREATE TABLE modpack_history_records (
	history_id TEXT NOT NULL REFERENCES modpack_histories(id) ON DELETE CASCADE,
	id TEXT NOT NULL,
	data TEXT NOT NULL,
	PRIMARY KEY (history_id, id)
);

CREATE TABLE modpack_history_sync (
	ssh_server_id TEXT NOT NULL PRIMARY KEY REFERENCES ssh_servers(id) ON DELETE CASCADE,
	synced_revision INTEGER NOT NULL DEFAULT 0,
	synced_hash TEXT NULL
);

CREATE TABLE modpack_first_runs (
	history_id TEXT NOT NULL PRIMARY KEY REFERENCES modpack_histories(id) ON DELETE CASCADE,
	state TEXT NOT NULL CHECK (state IN ('pending', 'running')),
	launch TEXT NULL
);
