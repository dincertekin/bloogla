# Running Bloogla

How to run Bloogla, update it and keep your site safe.

- [On your computer](#on-your-computer)
- [On a server](#on-a-server)
- [Settings before setup](#configuration)
- [Commands](#commands)
- [Updating](#updating)
- [Backups](#backups)
- [Posts: summary, updates and pinning](#posts-summary-updates-and-pinning)
- [Moving from WordPress](#moving-from-wordpress-and-exporting)

Bloogla keeps everything in the folder it starts from: `data/` (database and
backups), `uploads/` (images and videos) and `themes/`.

## On your computer

**Windows:** download `bloogla-x86_64-windows.exe` from the
[latest release](https://github.com/dincertekin/bloogla/releases/latest),
put it in its own folder (for example `Documents\Bloogla`) and open it. It
opens the setup page in your browser. Keep the window open while you use
your site.

The first time, Windows says "Windows protected your PC": click **More
info**, then **Run anyway**. If it asks about the network, choose **Private
networks** and **Allow**.

**Mac:** there's no download. Use Docker Desktop (see below), or install
[Rust](https://rustup.rs) and run `cargo build --release` in a copy of this
repository.

## On a server

Point your domain at the server first, and open ports 80 and 443.

**With Docker:**

```bash
docker run -d --name bloogla --restart unless-stopped -p 80:80 -p 443:443 \
  -v bloogla:/app -e BLOOGLA_TLS_DOMAINS=example.com ghcr.io/dincertekin/bloogla
docker logs bloogla   # open the setup link it prints
```

**Without Docker:** download `bloogla-x86_64-linux` (or `bloogla-aarch64-linux`
for ARM servers), rename it to `bloogla`, and start it in an empty folder:

```bash
chmod +x bloogla
BLOOGLA_TLS_DOMAINS=example.com ./bloogla   # open the setup link it prints
```

Bloogla gets its HTTPS certificate from Let's Encrypt by itself. To keep it
running, also after the server restarts, see
[the next section](#keep-it-running-on-linux).

To try it without a domain, leave out `BLOOGLA_TLS_DOMAINS` and open
`http://localhost:8080`.

### Keep it running on Linux

Most Linux servers have systemd, which starts Bloogla with the server and
again if it ever stops. Run these as root (or with `sudo`), with the program
you downloaded in the current folder:

```bash
useradd --system --home-dir /opt/bloogla --shell /usr/sbin/nologin bloogla
mkdir -p /opt/bloogla
mv bloogla /opt/bloogla/
chown -R bloogla:bloogla /opt/bloogla
```

Save this as `/etc/systemd/system/bloogla.service`, with your own domain:

```ini
[Unit]
Description=Bloogla
Wants=network-online.target
After=network-online.target

[Service]
User=bloogla
WorkingDirectory=/opt/bloogla
ExecStart=/opt/bloogla/bloogla
Environment=BLOOGLA_TLS_DOMAINS=example.com
Restart=on-failure
RestartSec=5
# Room for thousands of visitors at once (each one is an open file)
LimitNOFILE=65536
# Ports 80 and 443, without running as root
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=true
# Bloogla can only change its own folder
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
ReadWritePaths=/opt/bloogla

[Install]
WantedBy=multi-user.target
```

Then start it, and find the setup link in its log:

```bash
systemctl daemon-reload
systemctl enable --now bloogla
journalctl -u bloogla
```

Updates in **Settings → Updates** work as usual. For the
[commands](#commands), go to the folder and use Bloogla's account:
`cd /opt/bloogla && sudo -u bloogla ./bloogla reset-password`.

### Watching that it's up

Point an uptime monitor at `/health`. It answers 200 while the site works,
and 503 when the database can't be read.

## Configuration

Everything is set in the admin panel. These few settings are needed before
it exists:

| Variable              | Default                  | What it does |
| --------------------- | ------------------------ | ------------ |
| `BLOOGLA_TLS_DOMAINS` |                          | Your domains, comma-separated. Turns on HTTPS (port 443; port 80 redirects). |
| `BLOOGLA_TLS_EMAIL`   |                          | Where Let's Encrypt sends certificate notices. |
| `BLOOGLA_TLS_STAGING` | `false`                  | Use Let's Encrypt's test server while you try things. |
| `BLOOGLA_HTTP_PORT`   | `80`                     | The port that redirects to HTTPS. |
| `BLOOGLA_HOST`        | `0.0.0.0`                | Address to listen on. `127.0.0.1` behind a reverse proxy. |
| `BLOOGLA_PORT`        | `8080`                   | Port to listen on (without HTTPS). |
| `BLOOGLA_BASE_URL`    | `http://localhost:$PORT` | Your site's address, behind a reverse proxy. |
| `BLOOGLA_PRODUCTION`  | `false`                  | `true` behind a reverse proxy with HTTPS: secure cookies and HSTS. |
| `BLOOGLA_LOG`         | `info`                   | How much to log: `debug`, `info` or `warn`. |
| `BLOOGLA_LOG_FORMAT`  | text                     | `json` for one JSON object per line. |

## Commands

Only for getting back in when you can't sign in:

```bash
bloogla reset-password [EMAIL]   # set a new password (the owner's, without EMAIL)
bloogla disable-2fa EMAIL        # turn off two-factor login for someone who lost their phone
```

## Updating

Download a backup first (**Settings → Backup**). Then:

- **Linux:** **Settings → Updates → Install**. Bloogla downloads the new
  version, checks its signature and restarts in a few seconds.
- **Docker:** `docker pull ghcr.io/dincertekin/bloogla`, then
  `docker rm -f bloogla` and run the same `docker run` command again. Your
  site is in the `bloogla` volume.
- **Windows:** close Bloogla, replace the `.exe` with the new one, and open it.
- **Mac:** build the new version again.

When a new version changes the database, Bloogla first saves a copy of it as
`data/backups/before-update-….db` (the last 3 are kept).

### Undoing an update

An older version can't read a database that a newer one has changed, so put
the copy back too. **What was written since the update is lost**, so download
a backup first if you can.

1. Stop Bloogla.
2. Put the old program back: on Linux, rename `bloogla.old` to `bloogla`. On
   Windows, use the old `.exe`. With Docker, use the old version's image, like
   `ghcr.io/dincertekin/bloogla:1.5.0`.
3. If there is a `before-update-….db` from the day of the update: in `data/`,
   delete `bloogla.db-wal` and `bloogla.db-shm`, rename `bloogla.db` to
   `bloogla-newer.db`, and copy `backups/before-update-….db` to `bloogla.db`.
   Without one, the update didn't change the database: skip this step.
4. Start Bloogla.

### Checking for new versions

Bloogla only asks GitHub for new versions if you tick **Check for new
versions every day** in Settings → Updates. It can also install them by
itself (**Install new versions automatically**). Both are off at first.

## Backups

- **Download a backup:** **Settings → Backup** gives one `.zip` with your
  database, images and videos.
- **Restore:** in **Settings → Backup → Restore**, click **Choose backup
  file** and pick a `.zip` to see what's in it. **Restore this backup** saves your
  site as it is now in `data/backups/` first, then replaces everything.
- **Daily copies:** Bloogla keeps the last 7 days of the database in
  `data/backups/`. Turn this off in **Settings → Backup**.
- **Copies somewhere else:** backups on the server are lost with the server.
  In **Settings → Backup → Copy backups to storage**, fill in storage you
  rent from Backblaze B2, Cloudflare R2, Amazon S3 or another S3-compatible
  service (make a private bucket and a key that can write to it). Bloogla
  checks it by saving a small file, `bloogla-check.txt`, then sends a backup
  of the whole site every day as `bloogla-monday.zip`, `bloogla-tuesday.zip`
  and so on: the last 7 days. To restore one, download it from your
  storage's website and choose it under **Restore**. The Dashboard's
  **Site health** says when the last copy arrived, or why it didn't.
- **Keep `data/secret.key` with your backups.** Without it, you type your
  mail password again and everyone sets up two-factor login again.

If Bloogla won't start: stop it, unpack the backup `.zip` into its folder,
delete `data/bloogla.db-wal` and `data/bloogla.db-shm` if they're there, and
start it again.

## Email subscriptions

Readers can get new posts by email. Set up email first (**Settings →
Email**), then tick **Let readers subscribe to new posts by email** in
**Settings → Subscribers**. A "Get new posts by email" form appears under
your posts; readers confirm their address with a link.

When you publish a post with **Email this post to subscribers** ticked (in
the editor, under Status), subscribers get its title, its beginning and a
link to read it, within a minute of it appearing on your site. Each post is
sent once. Every email has an unsubscribe link, and you can remove people
in **Settings → Subscribers**.

Some email providers send only a few hundred emails a day; ask yours if you
expect many subscribers.

**Moving a list:** in **Settings → Subscribers**, add people from a `.csv`
file (from Mailchimp, Substack, Ghost or a spreadsheet) or a text file with
one address on each line. They aren't asked to confirm again, so add only
people who agreed to get your emails, and leave out anyone who unsubscribed.
**Download the list** saves everyone as a `.csv`.

Each tag also has its own feed, for readers who follow one topic:
`/tag/recipes/rss.xml`.

## Posts: summary, updates and pinning

All of these are beside the text in the editor.

- **Summary:** a sentence or two for lists, search results, shared links and
  subscriber emails. Without one, Bloogla uses the beginning of the text.
- **Author:** admins and editors can choose who wrote a post, once the site
  has more than one person.
- **Mark as updated:** shows readers and search engines that you changed a
  published post today. Leave it off for small fixes, like a typo.
- **Pin to the top:** keeps a post first in your list of posts. One post can
  be pinned at a time.

A cover picture's description, for people who use a screen reader, is the one
you give it in **Media**. **Related posts** appear under a post by themselves
when others share its categories or tags.

Answer readers in **Comments**, with **Reply**. Readers can reply to each
other under the post too.

## Author pages

Everyone who writes has a page with their posts, like `/author/ada-lovelace`,
from their first public post. Their name on a post leads to it. To add a photo
and a few words, click your name at the bottom of the admin's menu
(**Profile**). The address is made from your name once and stays the same if you change it.

## Moving from WordPress, and exporting

Both are in **Settings → Import & export**.

**Import from WordPress:**

1. In WordPress, go to **Tools → Export**, choose **All content** and download the file.
2. In Bloogla, click **Choose WordPress file** and pick it. You see what's in it before anything changes.
3. Click **Import**. Bloogla saves a backup first, then imports in the background.

What comes along: posts, pages, drafts, categories, tags,
approved comments, and the images on your old site (copied into Media).
People are matched by email; posts by someone who isn't here go to you.

Old addresses keep working: `/2024/05/lemon-cake/` leads to
`/post/lemon-cake`. For other old addresses, add them in **Settings →
Redirects**.

**Export:** **Download WordPress file** works with WordPress and most blog
tools. **Download Markdown files** gives one text file per post and page,
with the images. To copy the whole site, use Backup instead.
