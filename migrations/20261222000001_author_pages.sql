-- A page for each person who writes (/author/ada-lovelace): its address,
-- a few words about them and their photo. The address is given on the next
-- start, and stays the same when the name changes.
ALTER TABLE users ADD COLUMN slug TEXT;
ALTER TABLE users ADD COLUMN bio TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN photo TEXT NOT NULL DEFAULT '';
CREATE UNIQUE INDEX idx_users_slug ON users(slug);

-- What a category is about, shown on its page and in search results.
ALTER TABLE categories ADD COLUMN description TEXT NOT NULL DEFAULT '';
