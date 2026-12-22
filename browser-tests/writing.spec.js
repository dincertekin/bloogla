// Setting up a site and writing on it, in a real browser.
const { test, expect } = require("@playwright/test");
const { start, address, owner } = require("./site");

let site;

test.beforeAll(async ({ browser }) => {
    site = await start();
    const page = await browser.newPage();
    await page.goto(site.setupLink);
    await page.fill("[name=blog_name]", "Test Blog");
    await page.click("[data-next]");
    await page.fill("[name=name]", "Ada");
    await page.fill("[name=email]", owner.email);
    await page.fill("[name=password]", owner.password);
    await page.fill("[name=confirm_password]", owner.password);
    await page.click("[type=submit]");
    await expect(page).toHaveURL(`${address}/admin`);
    await page.close();
});

test.afterAll(() => site?.stop());

test.beforeEach(async ({ page }) => {
    await page.goto(`${address}/admin/login`);
    await page.fill("[name=email]", owner.email);
    await page.fill("[name=password]", owner.password);
    await page.click("[type=submit]");
    await expect(page).toHaveURL(`${address}/admin`);
});

const title = (page) => page.locator(".editor-title");
const text = (page) => page.locator("#visual-editor [contenteditable]");
const note = (page) => page.locator("[data-save-note]");

// Write a new post and save it; the page stays in the editor.
async function write(page, name, words, status) {
    await page.goto(`${address}/admin/posts/new`);
    await title(page).fill(name);
    await text(page).click();
    await page.keyboard.type(words);
    await page.selectOption("#status", status);
    await page.keyboard.press("ControlOrMeta+s");
    await expect(note(page)).toHaveText("Saved.");
    await expect(page).toHaveURL(/\/admin\/posts\/\d+\/edit$/);
}

test("a post written in the editor appears on the site", async ({ page, browser }) => {
    await write(page, "Lemon cake", "Mix, bake, eat.", "published");

    const visitor = await browser.newPage();
    await visitor.goto(`${address}/post/lemon-cake`);
    await expect(visitor.locator("h1")).toHaveText("Lemon cake");
    await expect(visitor.getByText("Mix, bake, eat.")).toBeVisible();
    // The writer's name leads to their page.
    await visitor.getByRole("link", { name: "Ada" }).first().click();
    await expect(visitor).toHaveURL(`${address}/author/ada`);
    await expect(visitor.getByText("Lemon cake").first()).toBeVisible();
    await visitor.close();
});

test("saving twice in a row works", async ({ page }) => {
    await write(page, "Two saves", "First.", "draft");
    await text(page).click();
    await page.keyboard.type(" Second.");
    await page.keyboard.press("ControlOrMeta+s");
    await expect(page.locator("#revisions [data-revision]")).toHaveCount(1);
    await expect(page.locator("#save-status .alert-error")).toHaveCount(0);
});

test("unsaved text comes back after the tab closes", async ({ page, context }) => {
    await page.goto(`${address}/admin/posts/new`);
    await title(page).fill("Half a thought");
    await text(page).click();
    await page.keyboard.type("Not finished");
    // The copy is saved a moment after typing stops.
    await page.waitForFunction(() =>
        Object.values(localStorage).some((copy) => copy.includes("Not finished")));
    await page.close();

    const again = await context.newPage();
    await again.goto(`${address}/admin/posts/new`);
    await again.click("#draft-restore");
    await expect(title(again)).toHaveValue("Half a thought");
    await expect(text(again)).toContainText("Not finished");
});

test("two people on one post don't replace each other's work unnoticed", async ({ page, context }) => {
    await write(page, "Shared story", "Start.", "draft");
    const other = await context.newPage();
    await other.goto(page.url());
    await text(other).click();
    await other.keyboard.type("Others. ");
    await other.keyboard.press("ControlOrMeta+s");
    await expect(note(other)).toHaveText("Saved.");

    await text(page).click();
    await page.keyboard.type(" Mine.");
    await page.keyboard.press("ControlOrMeta+s");
    await expect(page.locator("#save-status .alert-error")).toContainText("saved somewhere else");
    await expect(text(page)).toContainText("Mine.");

    // Now they know; saving again keeps theirs.
    await page.keyboard.press("ControlOrMeta+s");
    await expect(page.locator("#save-status .alert-error")).toHaveCount(0);
    await page.reload();
    await expect(text(page)).toContainText("Mine.");
    await expect(page.locator("#revisions [data-revision]")).toHaveCount(2);
});

test("a long title wraps instead of being cut off", async ({ page }) => {
    const long = "Strawberry jam, the way my grandmother made it every summer by the sea";
    await page.setViewportSize({ width: 390, height: 800 });
    await page.goto(`${address}/admin/posts/new`);
    const oneLine = (await title(page).boundingBox()).height;
    await title(page).fill(long);
    const fits = () => title(page).evaluate((field) =>
        field.scrollHeight <= field.clientHeight + 1 && field.scrollWidth <= field.clientWidth);
    expect((await title(page).boundingBox()).height).toBeGreaterThan(oneLine * 1.5);
    expect(await fits()).toBe(true);
    // Turning the phone changes how many lines it needs.
    await page.setViewportSize({ width: 320, height: 800 });
    await expect.poll(fits).toBe(true);
    // Enter goes on to the text instead of adding a line.
    await title(page).press("Enter");
    await page.keyboard.type("Wash them first.");
    await expect(title(page)).toHaveValue(long);
    await expect(text(page)).toContainText("Wash them first.");
});
