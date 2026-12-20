# Performance

Bloogla is made to run well on the smallest servers: one processor and 1 GB
of memory. This page shows how it was measured, so you can check it
yourself.

## What keeps it fast

- **Pages are kept in memory for 30 seconds.** Visitors who aren't signed
  in get a page that was already drawn; any change in the admin starts
  fresh. View counts and the contact form keep working.
- **Lists read small indexes,** not every post's text, so the home page,
  tags, categories and feeds stay quick with thousands of posts.
- **Pages are compressed** and small: the bundled themes load no outside
  files and score 100 on Lighthouse.

## Measured

A server limited to **1 processor and 1 GB of memory** (Docker on a
laptop), with a blog of 600 posts, 30 tags, 3 pages and 4,000 comments.
Visitors open a mix of pages like a real blog's: mostly posts, then the
home page, tags, older pages, the archive, the feed and search.

| | Bloogla 1.4 | Bloogla 1.5 |
| --- | --- | --- |
| Pages per second, at most | about 60 | about 1,000 |
| Typical answer at 500 pages a second | (too many) | 1 ms |
| Readers at once, each reading 10–40 seconds per page | about 800 | about 8,000 |
| Memory at the busiest | 306 MB | 669 MB (10,000 readers) |
| Pages that failed | 0 | 0 |

Above its limit Bloogla doesn't stop: pages take longer, and come back
quickly once the rush is over.

A rented server's processor is often slower than a laptop's, so expect
lower numbers there. Each reader connected at once also costs some memory
and processor time. On a busy site, put Cloudflare or a proxy like Caddy
in front: they share a few connections between all your visitors.

## Measure it yourself

You need [Docker](https://www.docker.com), [k6](https://k6.io) (or its
Docker image, `grafana/k6`), Python 3 and `sqlite3`. The scripts are in
[load-test/](load-test/).

1. Start Bloogla in a container with the server's limits, and finish setup
   with the link `docker logs bloogla-test` prints:

   ```bash
   docker run -d --name bloogla-test -p 8080:8080 --cpus=1 --memory=1g \
     --memory-swap=1g -v "$PWD/site:/app" ghcr.io/dincertekin/bloogla
   ```

2. Stop it, fill it with the sample blog, list its posts and tags for k6,
   and start it again:

   ```bash
   docker stop bloogla-test
   python3 load-test/seed.py site/data/bloogla.db
   sqlite3 site/data/bloogla.db "SELECT slug FROM posts WHERE is_page = 0" > load-test/slugs.txt
   sqlite3 site/data/bloogla.db "SELECT slug FROM tags" > load-test/tags.txt
   docker start bloogla-test
   ```

3. Send visitors. `capacity` asks for a steady number of pages a second;
   `readers` brings in readers who stay a while:

   ```bash
   cd load-test
   BASE=http://localhost:8080 MODE=capacity RATE=500 k6 run readers.js
   BASE=http://localhost:8080 MODE=readers \
     STAGES='[{"duration":"2m","target":2000}]' k6 run readers.js
   ```

   Watch memory and processor use with `docker stats bloogla-test`.

Don't open the database file while the container runs: on a Mac, reading it
from outside the container can cause errors.
