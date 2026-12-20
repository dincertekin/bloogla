"""Fill a set-up Bloogla database with a realistic, mid-sized blog:
600 posts, 30 tags, 3 pages and 4,000 comments.

Run it while Bloogla is stopped:  python3 seed.py data/bloogla.db
"""
import random
import sqlite3
import sys
from datetime import datetime, timedelta

random.seed(42)
db = sqlite3.connect(sys.argv[1])
cur = db.cursor()

WORDS = ("the of and to in is you that it he was for on are as with his they at be this "
         "have from or one had by word but not what all were we when your can said there use "
         "an each which she do how their if will up other about out many then them these so "
         "some her would make like him into time has look two more write go see number no way "
         "could people my than first water been call who oil its now find long down day did get "
         "come made may part garden kitchen travel morning coffee bread season river mountain "
         "recipe notebook letter window autumn winter summer spring city village market").split()

def sentence(n=None):
    n = n or random.randint(8, 22)
    s = " ".join(random.choice(WORDS) for _ in range(n))
    return s.capitalize() + "."

def paragraph():
    p = " ".join(sentence() for _ in range(random.randint(3, 7)))
    if random.random() < 0.3:
        p += f" Read more on [this page](https://example.org/{random.randint(1, 999)})."
    if random.random() < 0.3:
        p = p.replace(" the ", " **the** ", 1)
    return p

def markdown_body():
    parts = []
    for section in range(random.randint(3, 6)):
        if section:
            parts.append("## " + sentence(random.randint(3, 6))[:-1])
        for _ in range(random.randint(2, 4)):
            parts.append(paragraph())
        r = random.random()
        if r < 0.25:
            parts.append("\n".join(f"- {sentence(random.randint(4, 10))}" for _ in range(random.randint(3, 6))))
        elif r < 0.4:
            parts.append("```rust\nfn main() {\n    let total: u32 = (1..=10).sum();\n    println!(\"{total}\");\n}\n```")
        elif r < 0.5:
            parts.append("> " + sentence())
    return "\n\n".join(parts)

author_id = cur.execute("SELECT id FROM users ORDER BY id LIMIT 1").fetchone()[0]

tag_names = ["Travel", "Cooking", "Rust", "Gardening", "Books", "Photography", "Music", "Design",
             "Writing", "Coffee", "Running", "Cycling", "Film", "Notes", "Family", "Work",
             "Tools", "Linux", "Privacy", "Bread", "Hiking", "Art", "History", "Science",
             "Weekend", "Recipes", "Learning", "Home", "City", "Nature"]
for name in tag_names:
    cur.execute("INSERT INTO tags (name, slug) VALUES (?, ?)", (name, name.lower()))
tag_ids = [r[0] for r in cur.execute("SELECT id FROM tags")]

start = datetime(2024, 1, 1)
post_ids = []
for i in range(600):
    title = sentence(random.randint(3, 8))[:-1]
    slug = f"post-{i + 1}-" + "-".join(title.lower().split()[:4])
    published = start + timedelta(minutes=random.randint(0, 60 * 24 * 1050))
    cur.execute(
        "INSERT INTO posts (title, slug, content, status, published_at, is_page, author_id, views)"
        " VALUES (?, ?, ?, 'published', ?, 0, ?, ?)",
        (title, slug, markdown_body(), published.strftime("%Y-%m-%d %H:%M:%S"), author_id,
         random.randint(0, 5000)),
    )
    post_id = cur.lastrowid
    post_ids.append(post_id)
    for tag_id in random.sample(tag_ids, random.randint(1, 4)):
        cur.execute("INSERT INTO post_tags (post_id, tag_id) VALUES (?, ?)", (post_id, tag_id))

for slug, title in [("about", "About"), ("now", "Now"), ("colophon", "Colophon")]:
    cur.execute(
        "INSERT INTO posts (title, slug, content, status, is_page, author_id)"
        " VALUES (?, ?, ?, 'published', 1, ?)",
        (title, slug, markdown_body(), author_id),
    )

for _ in range(4000):
    cur.execute(
        "INSERT INTO comments (post_id, author_name, author_email, content, status)"
        " VALUES (?, ?, ?, ?, 'approved')",
        (random.choice(post_ids), random.choice(["Ayşe", "Mehmet", "Jonas", "Claire", "Rūta"]),
         "reader@example.org", paragraph()),
    )

db.commit()
print("posts", cur.execute("SELECT count(*) FROM posts").fetchone()[0],
      "comments", cur.execute("SELECT count(*) FROM comments").fetchone()[0])
