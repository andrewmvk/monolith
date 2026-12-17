CREATE TABLE instance_curseforge_content (
	file_id TEXT NOT NULL,
	project_id TEXT NOT NULL,

	PRIMARY KEY (file_id),
	FOREIGN KEY (file_id) REFERENCES instance_files(id) ON DELETE CASCADE
);

CREATE INDEX instance_curseforge_content_project_id
	ON instance_curseforge_content(project_id);
