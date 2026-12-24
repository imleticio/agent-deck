-- The root folder of the project's repository, without links; NULL: it has none yet, as in every
-- older project.
ALTER TABLE projects ADD COLUMN root_path TEXT;
CREATE UNIQUE INDEX projects_root_path ON projects(root_path);
