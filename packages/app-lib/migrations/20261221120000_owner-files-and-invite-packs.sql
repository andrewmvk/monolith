CREATE TABLE curseforge_file_blobs (
	file_id INTEGER NOT NULL PRIMARY KEY,
	sha1 TEXT NOT NULL,
	sha512 TEXT NOT NULL,
	size INTEGER NOT NULL,
	url TEXT NOT NULL
);

CREATE TABLE modpack_owner_files (
	history_id TEXT NOT NULL REFERENCES modpack_histories(id) ON DELETE CASCADE,
	path TEXT NOT NULL,
	data TEXT NOT NULL,
	text BLOB NULL,
	PRIMARY KEY (history_id, path)
);

ALTER TABLE server_invites ADD COLUMN modpack_files TEXT NULL;

DELETE FROM modpack_first_runs
WHERE history_id IN (
	SELECT id FROM modpack_histories WHERE ssh_server_id IS NOT NULL
);
