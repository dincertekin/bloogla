-- Categories: a short, fixed list of a site's sections (News, Reviews...),
-- kept apart from tags. A post can be in several.
CREATE TABLE categories (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    slug TEXT NOT NULL UNIQUE
);

CREATE TABLE post_categories (
    post_id INTEGER NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
    category_id INTEGER NOT NULL REFERENCES categories(id) ON DELETE CASCADE,
    PRIMARY KEY (post_id, category_id)
);

-- A category's posts, read from a small index (like idx_post_tags_tag).
CREATE INDEX idx_post_categories_category ON post_categories(category_id, post_id);
