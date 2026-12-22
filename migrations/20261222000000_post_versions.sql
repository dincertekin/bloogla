-- Goes up by one each time a post is saved, so the editor notices when
-- someone else saved it in the meantime.
ALTER TABLE posts ADD COLUMN version INTEGER NOT NULL DEFAULT 0;
