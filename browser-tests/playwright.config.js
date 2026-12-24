const { defineConfig, devices } = require("@playwright/test");

module.exports = defineConfig({
    // The tests in a file share one site, so they run one after another; the
    // two files run side by side.
    workers: 2,
    timeout: 30_000,
    forbidOnly: !!process.env.CI,
    use: { ...devices["Desktop Chrome"], locale: "en-US", actionTimeout: 5_000, screenshot: "only-on-failure" },
});
