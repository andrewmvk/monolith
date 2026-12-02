CREATE TABLE ssh_servers (
	id TEXT NOT NULL PRIMARY KEY,
	name TEXT NOT NULL,
	host TEXT NOT NULL,
	port INTEGER NOT NULL DEFAULT 22,
	username TEXT NOT NULL,
	auth_method TEXT NOT NULL CHECK (auth_method IN ('password', 'key_file')),
	private_key_path TEXT NULL,
	encrypted_secret BLOB NULL,
	host_key_fingerprint TEXT NULL,
	remote_root TEXT NOT NULL DEFAULT '/',
	capabilities TEXT NULL,
	join_address TEXT NULL,
	game_version TEXT NULL,
	loader TEXT NULL,
	loader_version TEXT NULL,
	modpack_source TEXT NULL CHECK (modpack_source IN ('modrinth', 'file', 'curseforge')),
	modpack_project_id TEXT NULL,
	modpack_version_id TEXT NULL,
	modpack_name TEXT NULL,
	modpack_version TEXT NULL,
	modpack_file_name TEXT NULL,
	created INTEGER NOT NULL,
	modified INTEGER NOT NULL
);

CREATE TABLE ssh_server_content (
	server_id TEXT NOT NULL REFERENCES ssh_servers(id) ON DELETE CASCADE,
	path TEXT NOT NULL,
	kind TEXT NOT NULL CHECK (kind IN ('mod', 'plugin', 'datapack', 'resourcepack', 'shader')),
	size INTEGER NOT NULL DEFAULT 0,
	modified INTEGER NOT NULL DEFAULT 0,
	sha1 TEXT NULL,
	sha512 TEXT NULL,
	project_id TEXT NULL,
	version_id TEXT NULL,
	update_version_id TEXT NULL,
	source TEXT NOT NULL DEFAULT 'modrinth',
	side TEXT NOT NULL DEFAULT 'both' CHECK (side IN ('server', 'client', 'both')),
	enabled INTEGER NOT NULL DEFAULT 1,
	side_locked INTEGER NOT NULL DEFAULT 0,
	embedded_name TEXT NULL,
	embedded_version TEXT NULL,
	embedded_icon BLOB NULL,
	curseforge_fingerprint INTEGER NULL,
	mod_id TEXT NULL,
	requires TEXT NULL,
	dependency_of TEXT NULL,
	PRIMARY KEY (server_id, path)
);

CREATE TABLE ssh_server_content_state (
	server_id TEXT NOT NULL PRIMARY KEY REFERENCES ssh_servers(id) ON DELETE CASCADE,
	revision INTEGER NOT NULL DEFAULT 0,
	synced_revision INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE ssh_server_modpack_content (
	server_id TEXT NOT NULL REFERENCES ssh_servers(id) ON DELETE CASCADE,
	path TEXT NOT NULL,
	PRIMARY KEY (server_id, path)
);

CREATE TABLE ssh_server_backups (
	id TEXT NOT NULL PRIMARY KEY,
	server_id TEXT NOT NULL REFERENCES ssh_servers(id) ON DELETE CASCADE,
	name TEXT NOT NULL,
	created INTEGER NOT NULL,
	selection TEXT NOT NULL
);

CREATE INDEX ssh_server_backups_server ON ssh_server_backups (server_id, created);
