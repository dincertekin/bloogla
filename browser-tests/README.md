# Browser tests

These open Bloogla in a real browser (Chromium) and use it like a person:
set up a site, write, publish. They check what `cargo test` can't: the
JavaScript in the admin. You need Node.js.

```bash
cargo build                                  # in Bloogla's main folder
cd browser-tests
npm install
npx playwright install chromium              # the first time
npm test
```

Each run starts its own Bloogla in a temporary folder, so your own site isn't
touched. If a test fails, a picture of the page is in `test-results/`.
