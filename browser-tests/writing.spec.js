// Setting up a site and writing on it, in a real browser.
const { test, expect } = require("@playwright/test");
const { start, address, owner } = require("./site");

let site;
let signedIn; // the cookies from setting up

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
    // Signing in for every test would run into the limit on sign-ins.
    await page.context().addCookies(signedIn);
});

const title = (page) => page.locator(".editor-title");
const text = (page) => page.locator("#visual-editor [contenteditable]");
const note = (page) => page.locator("[data-save-note]");

const button = (page, name) => page.getByRole("button", { name, exact: true });

// Write a new post and save or publish it; the page stays in the editor.
async function write(page, name, words, status) {
    await page.goto(`${address}/admin/posts/new`);
    await title(page).fill(name);
    await text(page).click();
    await page.keyboard.type(words);
    await button(page, status === "published" ? "Publish" : "Save draft").click();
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

test("a reader answers a comment under the post", async ({ page, browser }) => {
    await write(page, "Plum tart", "Slice the plums.", "published");
    const visitor = await browser.newPage();
    const comments = visitor.locator("article.comment");
    const send = async (name, words) => {
        await visitor.fill("[name=name]", name);
        await visitor.fill("[name=content]", words);
        // Faster than a person could, a comment is taken for a bot's.
        await visitor.waitForTimeout(4000);
        await visitor.getByRole("button", { name: "Post comment" }).click();
        await expect(visitor.locator(".comment-notice")).toBeVisible();
    };
    await visitor.goto(`${address}/post/plum-tart`);
    await send("Ada", "Which plums?");

    // The owner approves it by answering it.
    await page.goto(`${address}/admin/comments`);
    const waiting = page.locator("[data-item]", { hasText: "Which plums?" });
    await waiting.getByText("Approve and reply").click();
    await page.getByRole("textbox", { name: "Your reply to Ada" }).fill("Any ripe ones.");
    await waiting.getByRole("button", { name: "Reply", exact: true }).click();
    await expect(waiting).toHaveCount(0);

    await visitor.goto(`${address}/post/plum-tart`);
    await expect(comments).toHaveCount(2);
    await comments.nth(1).getByRole("button", { name: "Reply" }).click();
    await expect(visitor.locator("[name=content]")).toBeFocused();
    await expect(visitor.locator(".comment-replying span")).toHaveText("Reply to Ada");
    await expect(visitor.locator("[name=parent_id]")).not.toHaveValue("");
    await visitor.getByRole("button", { name: "Cancel" }).click();
    await expect(visitor.locator(".comment-replying")).toBeHidden();
    await expect(visitor.locator("[name=parent_id]")).toHaveValue("");
    await visitor.close();
});

test("marking a post as updated works without a reload, once", async ({ page }) => {
    await write(page, "Apple pie", "Peel the apples.", "published");
    // Its date is filled in, so saving again later doesn't move it to "now".
    await expect(page.getByLabel("Publish date")).not.toHaveValue("");
    await page.getByLabel("Mark as updated").check();
    await page.getByLabel("Summary").fill("A pie for autumn.");
    await page.keyboard.press("ControlOrMeta+s");
    // The box is empty again, and the date can be taken away.
    await expect(page.getByLabel("Remove the updated date")).toBeVisible();
    await expect(page.getByLabel("Mark as updated")).not.toBeChecked();
    await page.goto(`${address}/post/apple-pie`);
    await expect(page.locator(".dt-updated")).toContainText("Updated");
    await expect(page.locator("meta[name=description]")).toHaveAttribute("content", "A pie for autumn.");
});

test("a box from the theme looks like a box, and is edited in fields", async ({ page }) => {
    await write(page, "Boxes", "Words.", "draft");
    // Saved through the page's own form, then opened again.
    await page.evaluate(async () => {
        const form = document.getElementById("editor-form");
        const data = new URLSearchParams(new FormData(form));
        data.set("content", '[note "Mind the gap." kind="warning"]\n\nWords.');
        await fetch(form.action, { method: "POST", body: data });
        window.skipUnloadWarning = true;
    });
    await page.reload();
    const box = page.locator(".theme-box");
    await expect(box).toHaveText("Mind the gap.");

    await box.click();
    await expect(box.getByText("Note", { exact: true })).toBeVisible();
    await box.getByLabel("Text of “Note”").fill('Say "hello" [now]');
    await box.getByRole("button", { name: "Done" }).click();
    await expect(box).toHaveText("Say ”hello” (now)");
    await expect(page.locator("#content")).toHaveValue('[note "Say ”hello” (now)" kind="warning"]\n\nWords.');

    // Enter opens it again, Remove takes it out, and Undo brings it back.
    await page.keyboard.press("Enter");
    await box.getByRole("button", { name: "Remove" }).click();
    await expect(box).toHaveCount(0);
    await page.keyboard.press("ControlOrMeta+z");
    await expect(box).toHaveText("Say ”hello” (now)");
});

test("saving keeps a draft a draft, and one button publishes it", async ({ page }) => {
    await write(page, "Pear cake", "Peel.", "draft");
    await text(page).click();
    await page.keyboard.press("ControlOrMeta+s");
    await expect(button(page, "Publish")).toBeVisible();
    // A date to come makes it wait.
    await button(page, "Publish later").click();
    await page.getByLabel("Publish date").fill("2099-01-01T09:00");
    await button(page, "Schedule").click();
    await expect(page.locator("#editor-state")).toHaveText("Scheduled");
    await expect(button(page, "Save")).toBeVisible();

    await button(page, "Make draft").click();
    await expect(page.locator("#editor-state")).toHaveText("Draft");
    await page.getByLabel("Publish date").fill("");
    await button(page, "Publish").click();
    await expect(page.locator("#editor-state")).toHaveText("View it on your site");
    // Enter in a field saves, and doesn't change what the post is.
    await page.getByLabel("Publish date").press("Enter");
    await expect(note(page)).toHaveText("Saved.");
    await expect(page.locator("#editor-state")).toHaveText("View it on your site");
});

test("formatting shows over selected words", async ({ page }) => {
    await write(page, "Bold words", "Salt", "draft");
    const bar = page.getByRole("toolbar", { name: "Formatting" });
    await expect(bar).toBeHidden();
    await text(page).getByText("Salt").dblclick({ position: { x: 12, y: 12 } });
    await expect(bar).toBeVisible();
    await bar.getByRole("button", { name: "Bold" }).click();
    await expect(page.locator("#content")).toHaveValue("**Salt**");
    await expect(bar).toBeVisible();
    await page.keyboard.press("ArrowRight");
    await expect(bar).toBeHidden();
});

test("+ on an empty line adds a list or a box, also with the keyboard", async ({ page }) => {
    await write(page, "Adding", "Words.", "draft");
    const plus = button(page, "Add to the text");
    await text(page).click();
    await page.keyboard.press("ControlOrMeta+End");
    await expect(plus).toBeHidden();
    await page.keyboard.press("Enter");
    await plus.click();
    await page.getByRole("menuitem", { name: "Bulleted list" }).click();
    await page.keyboard.type("Flour");
    await expect(page.locator("#content")).toHaveValue(/Words\.\n\n- Flour/);
    // Enter twice leaves the list.
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await plus.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("menuitem").first()).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menu")).toBeHidden();
    await expect(text(page)).toBeFocused();

    await plus.click();
    await page.getByRole("menuitem", { name: "Note" }).click();
    const box = page.locator(".theme-box");
    await box.getByLabel("Text of “Note”").fill("Mind the gap.");
    await box.getByRole("button", { name: "Done" }).click();
    await expect(box).toHaveText("Mind the gap.");

    // A contact form is changed the same way: Enter while it's selected.
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await plus.click();
    await page.getByRole("menuitem", { name: "Contact form" }).click();
    await page.keyboard.press("Enter");
    await expect(page.locator("#content")).toHaveValue(/\[contact-form\]/);
    await page.keyboard.press("Enter");
    await page.locator("#contact-heading").fill("Say hi");
    await page.keyboard.press("Enter");
    await expect(page.locator("#content")).toHaveValue(/\[contact-form title="Say hi"\]/);
});
