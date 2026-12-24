// Things in the admin move smoothly: nothing jumps, and saving or ticking
// doesn't move what you're looking at.
const { test, expect } = require("@playwright/test");
const { start, address, owner } = require("./site");

let site;
let signedIn;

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
    signedIn = await page.context().cookies();
    await page.close();
});

test.afterAll(() => site?.stop());

test.beforeEach(async ({ page }) => {
    await page.context().addCookies(signedIn);
});

// Notes where an element is on every frame, until `stop` gives the list back.
async function follow(page, selector) {
    await page.evaluate((selector) => {
        const element = document.querySelector(selector);
        window.places = [];
        const note = () => {
            if (element.isConnected) window.places.push(element.getBoundingClientRect().top);
            window.following = requestAnimationFrame(note);
        };
        note();
    }, selector);
    return () => page.evaluate(() => (cancelAnimationFrame(window.following), window.places));
}

test("rows glide together when one is deleted, and one that's added opens up", async ({ page }) => {
    await page.goto(`${address}/admin/tags`);
    for (const name of ["Bread", "Cake", "Soup"]) {
        await page.fill("[name=name]", name);
        await page.click("text=Add tag");
        await expect(page.locator("#tag-list [data-item]").first()).toContainText(name);
    }
    // Soup, Cake, Bread and a new site's own tags. Delete one from the middle
    // and watch the last.
    await page.waitForTimeout(400);
    const count = await page.locator("#tag-list [data-item]").count();
    const last = `#${await page.locator("#tag-list [data-item]").last().getAttribute("id")}`;
    const stop = await follow(page, last);
    await page.locator("#tag-list [data-item]", { hasText: "Cake" }).getByRole("button", { name: "Delete" }).click();
    await page.click("#confirm-delete");
    await expect(page.locator("#tag-list [data-item]")).toHaveCount(count - 1);
    await page.waitForTimeout(200);

    const places = await stop();
    const [from, to] = [places[0], places.at(-1)];
    expect(to).toBeLessThan(from - 30);
    // Seen on the way (not a jump), always upwards, and never past its place.
    expect(places.filter((place) => place < from - 2 && place > to + 2).length).toBeGreaterThan(2);
    for (let i = 1; i < places.length; i++) expect(places[i]).toBeLessThanOrEqual(places[i - 1] + 0.5);
});

test("saving doesn't move the button", async ({ page }) => {
    await page.goto(`${address}/admin/profile`);
    const button = page.locator("[data-tab-panel=about] [type=submit]");
    const before = await button.boundingBox();
    await button.click();
    await expect(page.locator("[data-tab-panel=about] .form-status")).toContainText("Saved");
    expect(await button.boundingBox()).toEqual(before);
});

test("ticking a post or moving one to the trash doesn't push the list down", async ({ page }) => {
    for (const name of ["Lemon cake", "Rye bread"]) {
        await page.goto(`${address}/admin/posts/new`);
        await page.locator(".editor-title").fill(name);
        await page.keyboard.press("ControlOrMeta+s");
        await expect(page).toHaveURL(/\/edit$/);
    }
    await page.goto(`${address}/admin/posts`);
    const list = page.locator("#post-list");
    const top = async () => (await list.boundingBox()).y;
    const before = await top();
    await list.locator(".row-pick").first().check();
    await expect(page.locator("[data-bulk-bar]")).toBeVisible();
    expect(await top()).toBe(before);
    await page.click("[data-bulk-clear]");
    await list.locator("[data-item]").first().hover();
    await list.getByRole("button", { name: "Move to trash" }).first().click();
    await expect(page.locator("#trash-notice")).toContainText("moved to the trash");
    expect(await top()).toBe(before);
});

test("Undo brings the last post back where it was, after deleting several", async ({ page }) => {
    for (const name of ["First", "Second", "Third"]) {
        await page.goto(`${address}/admin/posts/new`);
        await page.locator(".editor-title").fill(name);
        await page.keyboard.press("ControlOrMeta+s");
        await expect(page).toHaveURL(/\/edit$/);
    }
    await page.goto(`${address}/admin/posts`);
    const titles = page.locator("#post-list .row-title");
    const before = await titles.allTextContents();
    for (const name of ["Third", "Second"]) {
        await page.locator("#post-list [data-item]", { hasText: name }).getByRole("button", { name: "Move to trash" }).click();
        await expect(page.locator("#trash-notice")).toContainText(name);
    }
    await page.getByRole("button", { name: "Undo" }).click();
    await expect(titles.filter({ hasText: "Second" })).toBeVisible();
    await expect(page.locator("#trash-notice")).toBeEmpty();
    expect(await titles.allTextContents()).toEqual(before.filter((name) => name !== "Third"));
});

test("a post opens from anywhere in its row, and its links become fields", async ({ page }) => {
    await page.goto(`${address}/admin/posts/new`);
    await page.locator(".editor-title").fill("Rows");
    await page.keyboard.press("ControlOrMeta+s");
    await expect(page).toHaveURL(/\/edit$/);
    await page.goto(`${address}/admin/posts`);
    const row = page.locator("#post-list [data-item]", { hasText: "Rows" });
    await row.locator(".row-pick").click();
    await expect(row.locator(".row-pick")).toBeChecked();
    const { x, y, width, height } = await row.boundingBox();
    await page.mouse.click(x + width / 2, y + height - 4);
    await expect(page).toHaveURL(/\/edit$/);

    // The menu: a name and an address on each row.
    await page.goto(`${address}/admin/themes#menu`);
    await page.getByRole("button", { name: "Add a link" }).click();
    await page.locator("[data-menu-label]").last().fill("Bread");
    await page.locator("[data-menu-url]").last().fill("/bread");
    await page.getByRole("button", { name: "Save changes" }).click();
    await expect(page.locator(".form-status")).toContainText("Saved");
    await page.goto(address);
    await expect(page.getByRole("link", { name: "Bread" }).first()).toHaveAttribute("href", "/bread");
});

test("on a touch screen, … opens what can be done with a post", async ({ browser }) => {
    const context = await browser.newContext({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 800 } });
    await context.addCookies(signedIn);
    const page = await context.newPage();
    await page.goto(`${address}/admin/posts/new`);
    await page.locator(".editor-title").fill("Fingers");
    await page.getByRole("button", { name: "Save draft" }).tap();
    await expect(page).toHaveURL(/\/edit$/);
    await page.goto(`${address}/admin/posts`);
    const row = page.locator("#post-list [data-item]", { hasText: "Fingers" });
    const trash = row.getByRole("button", { name: "Move to trash" });
    await expect(trash).toBeHidden();
    await row.getByRole("button", { name: "More for “Fingers”" }).tap();
    await trash.tap();
    await expect(page.locator("#trash-notice")).toContainText("Fingers");
    await context.close();
});

test("clicking quickly from page to page never loses a click", async ({ page }) => {
    await page.goto(`${address}/admin`);
    const places = [];
    for (const path of ["posts", "pages", "media", "comments", "categories", "tags", "users"]) {
        const box = await page.locator(`.sidebar a[href="/admin/${path}"]`).boundingBox();
        places.push([path, box.x + 40, box.y + box.height / 2]);
    }
    for (const [path, x, y] of places) {
        // As soon as the last page is there, while it's still moving in.
        await page.mouse.click(x, y);
        await page.waitForURL(`${address}/admin/${path}`, { timeout: 2000, waitUntil: "commit" });
        await page.waitForFunction(() => document.readyState !== "loading");
    }
    // In the content too, not only in the sidebar.
    await page.goto(`${address}/admin/users`);
    await page.locator('.sidebar a[href="/admin/posts"]').click({ noWaitAfter: true });
    await page.waitForURL(`${address}/admin/posts`, { waitUntil: "commit" });
    await page.waitForFunction(() => document.querySelector(".page-header .btn-primary") && document.readyState !== "loading");
    const button = await page.locator(".page-header .btn-primary").boundingBox();
    await page.mouse.click(button.x + 20, button.y + button.height / 2);
    await expect(page).toHaveURL(`${address}/admin/posts/new`, { timeout: 2000 });
});
