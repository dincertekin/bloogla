-- A post's own summary, for lists, search results and shared links ('' uses
-- the beginning of the post), and when its writer last marked it as updated.
ALTER TABLE posts ADD COLUMN summary TEXT NOT NULL DEFAULT '';
ALTER TABLE posts ADD COLUMN updated_at DATETIME;
-- The sitemap asks which posts were updated; few are, so this stays small.
CREATE INDEX idx_posts_updated ON posts(updated_at) WHERE updated_at IS NOT NULL;

-- The comment a reply answers. When that one is deleted, the reply stays.
ALTER TABLE comments ADD COLUMN parent_id INTEGER REFERENCES comments(id) ON DELETE SET NULL;
CREATE INDEX idx_comments_parent ON comments(parent_id) WHERE parent_id IS NOT NULL;
