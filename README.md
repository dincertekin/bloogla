<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/banner-dark.png">
    <img src=".github/assets/banner-light.png" alt="Bloogla: the whole blog, in one file" width="100%">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/dincertekin/bloogla/releases/latest"><img src="https://img.shields.io/github/v/release/dincertekin/bloogla?color=111827" alt="Latest release"></a>
  <a href="https://github.com/dincertekin/bloogla/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/dincertekin/bloogla/ci.yml?label=tests" alt="Tests"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-111827" alt="MIT license"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#features">Features</a> ·
  <a href="#themes">Themes</a> ·
  <a href="#questions">Questions</a> ·
  <a href="docs/running.md">Docs</a>
</p>

Bloogla is a blog you run yourself, without the upkeep. One program holds
the site, the admin and the HTTPS certificate: no PHP, no database server,
no plugins. Copy it to a server, open the link it prints, and start writing.

- **Simple:** set up in the browser, write in a visual editor.
- **Fast:** about 1,000 pages a second on a server with 1 CPU and 1 GB of
  memory ([how we measured](docs/performance.md)).
- **Safe:** two-factor login, signed updates, strict security by default.
- **Yours:** everything in one folder, one-click backups, no tracking.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/screenshot-site-dark.webp">
  <img src=".github/assets/screenshot-site-light.webp" alt="A blog running on Bloogla with the default theme">
</picture>

<table>
  <tr>
    <td width="50%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/screenshot-editor-dark.webp">
  <img src=".github/assets/screenshot-editor-light.webp" alt="The visual editor in the admin">
</picture><br><b>The visual editor</b></td>
    <td width="50%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/screenshot-themes-dark.webp">
  <img src=".github/assets/screenshot-themes-light.webp" alt="Choosing a theme in the admin">
</picture><br><b>Choosing a theme</b></td>
  </tr>
</table>

## Quick start

**Windows:** download `bloogla-x86_64-windows.exe` from the
[latest release](https://github.com/dincertekin/bloogla/releases/latest) and
open it. The setup page opens in your browser.

**A server with Docker** (point your domain at the server first):

```bash
docker run -d --name bloogla --restart unless-stopped -p 80:80 -p 443:443 \
  -v bloogla:/app -e BLOOGLA_TLS_DOMAINS=example.com ghcr.io/dincertekin/bloogla
docker logs bloogla   # open the setup link it prints
```

**A Linux server without Docker:** download the program from the
[latest release](https://github.com/dincertekin/bloogla/releases/latest), then:

```bash
chmod +x bloogla-x86_64-linux
BLOOGLA_TLS_DOMAINS=example.com ./bloogla-x86_64-linux
```

The HTTPS certificate comes from Let's Encrypt by itself. On a Mac, use
Docker. Everything else is in [Running Bloogla](docs/running.md).

## Features

- **Writing:** a visual editor, drafts, scheduled posts, pages, categories
  and tags, pictures, videos and embeds, revisions and a trash.
- **Your site:** seven themes in light and dark, menus, search, comments, a
  contact form and email subscriptions.
- **Found on Google:** clean addresses, a sitemap, RSS, structured data and
  Google News.
- **Analytics:** views and referring sites, without cookies. Google
  Analytics or AdSense only if you add them.
- **People:** admins, editors and authors, with two-factor login.
- **Peace of mind:** built-in HTTPS, daily backups (also to S3-compatible
  storage), one-click restore and signed updates.
- **Moving in and out:** import from WordPress, export as a WordPress file
  or Markdown.
- **Five languages:** English, Deutsch, Français, Lietuvių and Türkçe.

## Themes

<table>
  <tr>
    <td align="center" width="25%"><img src="themes/default/static/preview.svg" alt="Default theme"><br><b>Default</b><br>A clean blog</td>
    <td align="center" width="25%"><img src="themes/gazette/static/preview.svg" alt="Gazette theme"><br><b>Gazette</b><br>A newspaper</td>
    <td align="center" width="25%"><img src="themes/story/static/preview.svg" alt="Story theme"><br><b>Story</b><br>Calm reading</td>
    <td align="center" width="25%"><img src="themes/notebook/static/preview.svg" alt="Notebook theme"><br><b>Notebook</b><br>Quiet writing</td>
  </tr>
  <tr>
    <td align="center" width="25%"><img src="themes/brief/static/preview.svg" alt="Brief theme"><br><b>Brief</b><br>News for a business</td>
    <td align="center" width="25%"><img src="themes/folio/static/preview.svg" alt="Folio theme"><br><b>Folio</b><br>Photographs first</td>
    <td align="center" width="25%"><img src="themes/atelier/static/preview.svg" alt="Atelier theme"><br><b>Atelier</b><br>Warm and friendly</td>
    <td></td>
  </tr>
</table>

Change a theme's logo, colors and menu in **Appearance**, without code.
Themes are plain HTML and CSS, so you can also [make your own](docs/themes.md).

## Questions

**Is it free?**
Yes. Bloogla is open source under the MIT license, with no paid version.

**Can I move my WordPress site?**
Yes. In WordPress, use **Tools → Export**, then import the file in
Bloogla's **Settings → Import & export**. Posts, pages, categories, tags,
comments and images come along, and old addresses keep working.
[More](docs/running.md#moving-from-wordpress-and-exporting).

**How do updates work?**
Download a backup first (**Settings → Backup**). On Linux, **Settings →
Updates → Install** checks the new version is a genuine, signed Bloogla and
restarts in a few seconds. With Docker, pull the new image and start the
container again; on Windows, replace the `.exe`.
[More](docs/running.md#updating).

**Does it track my visitors?**
No. View counts use no cookies and store no IP addresses, and pages load
nothing from other servers unless you add a service yourself.

**What if I want to leave?**
Export everything as a WordPress file or as Markdown. A backup `.zip` holds
the whole site.

## Contributing

Bug reports, translations, themes and code are all welcome.

- **Translate** into your language, no programming needed:
  [how](docs/translating.md).
- **Code:** start with [CONTRIBUTING.md](CONTRIBUTING.md).
- **Security issue?** Please report it [privately](SECURITY.md).

More guides: [Running Bloogla](docs/running.md) ·
[Writing themes](docs/themes.md) · [Security](docs/security.md) ·
[Performance](docs/performance.md)

## Support Bloogla

Bloogla is free and stays free. If it helps you,
[buy me a coffee](https://buymeacoffee.com/dincertekin), click **Sponsor**
above, or give it a star so more people find it. Thank you!

## License

[MIT](LICENSE) © Dinçer Tekin
