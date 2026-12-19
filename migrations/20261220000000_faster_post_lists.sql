-- Faster public pages. Without these, every post page read every post in
-- full (text included) to find the older and newer post and the tags in use.
--
-- The posts that visitors see, by publish date. It holds every column the
-- "older/newer post" and "tags in use" queries need, so SQLite answers them
-- from this small index instead of reading each post's text.
-- `datetime(published_at)` matches those queries exactly, so they can use it;
-- `published_at` itself is there too, because older SQLite versions read it
-- from the table otherwise.
CREATE INDEX idx_posts_listed
    ON posts(is_page, datetime(published_at), id, status, trashed_at, published_at, title, slug);

-- A tag's posts (its page and feed). The table's own key starts with the
-- post, so it can't find "posts with this tag" without reading it all.
CREATE INDEX idx_post_tags_tag ON post_tags(tag_id, post_id);
