// Behaviour shared by every admin page. Loaded by admin/templates/layout.html
// (and the setup page). The admin panel's Content Security Policy forbids
// inline scripts, so page behaviour lives in files like this one and is
// switched on with data- attributes in the HTML:
//
//   data-delete-url="/admin/posts/1"   button that asks before deleting
//   data-open-modal="theme-modal"      button that opens a modal by id
//   data-modal-close                   button that closes its modal
//   data-copy="text"                   button that copies text (data-copied /
//                                      data-copy-failed: what it says after)
//   data-reset-on-success              htmx form emptied after a successful save
//   data-clear-on-success="#id"        element emptied after a successful save
//   data-clear-on-open                 element in a modal, emptied when it opens
//   data-navigate="lang"               <select> that reloads with ?lang=<value>
//   data-empty-text="..."              list that shows this text when empty
//   data-menu-toggle                   button that opens the menu on phones
//   data-tabs / data-tab-panel="x"     tabs that show one panel at a time
//   data-live (with an id)             part of the page fetched again after a
//                                      change, so it never shows old values
//   data-bulk                          form that changes the ticked rows at
//                                      once (data-bulk-bar, -count, -all, -clear)
//   data-row-more                      "…" that opens a row's actions (.row-menu)
//   data-steps                         card whose answer is its next step
//                                      (Restore, Import): no "saved" check
//
// And, without any attribute: every password field gets an eye button to
// show what was typed, a refused form shakes its button, a saved one
// shows a check that draws itself, removed rows close up smoothly and counts
// in the menu bounce when they change (see "Feel" below and "MOTION" in
// style.css).

// ---- Motion: how things come, go and move ----
// Every list, box and message on every admin page moves with these, so they
// all feel the same and nothing jumps.

const lessMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
const MOVE = { duration: 240, easing: "cubic-bezier(0.2, 0, 0, 1)" };

// The room an element takes up now, also in the middle of a movement.
function roomOf(element) {
    const style = getComputedStyle(element);
    const names = ["height", "minHeight", "marginTop", "marginBottom", "paddingTop", "paddingBottom",
        "borderTopWidth", "borderBottomWidth", "opacity"];
    return Object.fromEntries(names.map((name) => [name, style[name]]));
}

// No room at all. In a list with gaps, its gap goes too.
function noRoom(element) {
    const gap = parseFloat(getComputedStyle(element.parentElement).rowGap) || 0;
    return { height: "0px", minHeight: "0px", marginTop: "0px", marginBottom: `${-gap}px`, paddingTop: "0px",
        paddingBottom: "0px", borderTopWidth: "0px", borderBottomWidth: "0px", opacity: 0 };
}

// The movement each element is in, so a new one starts from where it is.
const moving = new WeakMap();

// When the movement that's going on ends. Other work waits for it, so it
// never makes a movement stutter.
let movingUntil = 0;
const afterMovement = () => new Promise((resolve) => setTimeout(resolve, Math.max(0, movingUntil - performance.now())));

function changeRoom(element, from, to, after = () => { }) {
    moving.get(element)?.cancel();
    element.style.overflow = "hidden";
    movingUntil = performance.now() + MOVE.duration + 40;
    // `fill` keeps a closed element closed until it's taken off the page.
    const movement = element.animate([from, to], { ...MOVE, fill: "forwards" });
    moving.set(element, movement);
    movement.onfinish = after;
}

// Close up: the element shrinks to nothing and what's below glides up into
// its place. `after` runs once it's closed.
function closeUp(element, after) {
    if (lessMotion.matches) return after?.();
    changeRoom(element, roomOf(element), noRoom(element), after);
}

// Open up: the other way round, for something new on the page.
function openUp(element) {
    if (lessMotion.matches) return;
    const from = moving.has(element) ? roomOf(element) : noRoom(element);
    moving.get(element)?.cancel();
    changeRoom(element, from, roomOf(element), () => settle(element));
}

// Back to an ordinary element, with no trace of the movement.
function settle(element) {
    moving.get(element)?.cancel();
    moving.delete(element);
    element.style.overflow = "";
}

// The element's content changed: go gently from its old height to the new.
function changeHeight(element, height) {
    const now = element.offsetHeight;
    if (height === now || lessMotion.matches) return;
    changeRoom(element, { height: `${height}px` }, { height: `${now}px` }, () => settle(element));
}

// A browser gets ready for animations at the first one on a page, which
// makes that one stutter. So the first is one nobody sees, right after the
// page is there.
window.addEventListener("load", () => setTimeout(() => {
    const rehearsal = document.createElement("div");
    rehearsal.className = "visually-hidden";
    rehearsal.setAttribute("aria-hidden", "true");
    document.body.append(rehearsal);
    openUp(rehearsal);
    glide([rehearsal], () => (rehearsal.style.top = "1px"));
    closeUp(rehearsal, () => rehearsal.remove());
}, 300));

// Where elements are on the screen, for `glideFrom`.
const placesOf = (elements) => new Map(elements.map((element) => [element, element.getBoundingClientRect()]));

// Let elements glide to where they are now from where they were ("FLIP":
// they're already in their new place, and the animation starts at the old).
function glideFrom(places) {
    for (const element of places.keys()) moving.get(element)?.cancel();
    if (lessMotion.matches) return;
    movingUntil = performance.now() + MOVE.duration + 40;
    const steps = [...places].map(([element, old]) => {
        const now = element.getBoundingClientRect();
        return [element, old.left - now.left, old.top - now.top];
    });
    for (const [element, x, y] of steps) {
        if (!x && !y) continue;
        moving.set(element, element.animate([{ transform: `translate(${x}px, ${y}px)` }, { transform: "none" }], MOVE));
    }
}

// Change the order or number of elements with `change`; they glide there.
function glide(elements, change) {
    const places = placesOf(elements);
    change();
    glideFrom(places);
}

// A card in a grid: it fades where it is while the others close the gap.
function liftOut(card) {
    const others = [...card.parentElement.children].filter((other) => other !== card);
    const { offsetLeft, offsetTop, offsetWidth, offsetHeight } = card;
    glide(others, () => {
        Object.assign(card.style, {
            position: "absolute",
            left: `${offsetLeft}px`,
            top: `${offsetTop}px`,
            width: `${offsetWidth}px`,
            height: `${offsetHeight}px`,
        });
    });
    if (!lessMotion.matches) card.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 140, fill: "forwards" });
}

// Whatever an htmx button removes (hx-swap="delete swap:260ms") closes up
// first; htmx takes it off the page when that time is over.
document.addEventListener("htmx:beforeSwap", (event) => {
    const { requestConfig, target, shouldSwap } = event.detail;
    const swap = requestConfig?.elt?.getAttribute?.("hx-swap") || "";
    if (!shouldSwap || !swap.startsWith("delete") || !target) return;
    if (getComputedStyle(target.parentElement).display === "grid") liftOut(target);
    else closeUp(target);
});

// Something new at the top of a list (hx-swap="afterbegin") opens up.
document.addEventListener("htmx:afterSwap", (event) => {
    const { requestConfig, target } = event.detail;
    const swap = requestConfig?.elt?.getAttribute?.("hx-swap") || "";
    const added = target?.firstElementChild;
    if (!swap.startsWith("afterbegin") || !added?.matches("[data-item]")) return;
    syncEmptyList(target);
    openUp(added);
});

// After an upload the whole picture list is replaced: the pictures that were
// there glide to their new places, and the new ones fade in.
let picturePlaces = new Map();
document.addEventListener("htmx:beforeSwap", (event) => {
    if (event.detail.target?.id !== "media-page") return;
    picturePlaces = new Map([...document.querySelectorAll("#media-list [data-item]")]
        .map((card) => [card.id, card.getBoundingClientRect()]));
});
document.addEventListener("htmx:afterSwap", () => {
    if (picturePlaces.size === 0) return;
    const cards = [...document.querySelectorAll("#media-list [data-item]")];
    glideFrom(new Map(cards.filter((card) => picturePlaces.has(card.id)).map((card) => [card, picturePlaces.get(card.id)])));
    cards.filter((card) => !picturePlaces.has(card.id)).forEach((card) => card.classList.add("fade-in"));
    picturePlaces = new Map();
});

// ---- A message kept across a reload ----
// Some changes affect the whole page, like its language. The server then
// answers with HX-Trigger: reload-page and the message to show. In order:
// the button draws its check (the message isn't shown on the old page), the
// same page loads again in place, with no page transition (it would look
// like a refresh), and the message appears in the same form (found by its
// hx-post address; Settings has two forms with the same one, so also by
// which of them it was).

const FLASH_KEY = "bloogla:flash";
const formsPostingTo = (url) => [...document.querySelectorAll("form[hx-post]")].filter((f) => f.getAttribute("hx-post") === url);

function reloadWithMessage(form, html) {
    const url = form ? form.getAttribute("hx-post") : "";
    const flash = {
        path: location.pathname,
        url,
        index: formsPostingTo(url).indexOf(form),
        html,
        hash: location.hash,
    };
    try {
        sessionStorage.setItem(FLASH_KEY, JSON.stringify(flash));
    } catch { }
    reloadingInPlace = true;
    // Without the #tab this is a real page load, which browsers can cross-fade;
    // the tab is opened again from the flash below.
    location.replace(location.pathname + location.search);
}

// Going to another page: the old content fades out and the new one rises in
// ("moving between pages" in style.css). Reloading the same page skips that on
// both sides, so it's swapped in place.
const mainContent = document.querySelector(".main-content");
let reloadingInPlace = false;
window.addEventListener("pageswap", (event) => {
    if (reloadingInPlace) event.viewTransition?.skipTransition();
    else mainContent?.style.setProperty("view-transition-name", "page");
});
// When the browser brings back a page it kept (the Back button).
window.addEventListener("pagereveal", () => mainContent?.style.removeProperty("view-transition-name"));
// A click ends the movement, so what it opens is in its right place at once.
document.addEventListener("click", () => document.activeViewTransition?.skipTransition(), true);

let flash = null;
try {
    flash = JSON.parse(sessionStorage.getItem(FLASH_KEY));
    sessionStorage.removeItem(FLASH_KEY);
} catch { }
if (flash && flash.path === location.pathname) {
    // The tab first, before the page is drawn; then the message.
    if (flash.hash && !location.hash) history.replaceState(null, "", flash.hash);
    window.addEventListener("pagereveal", (event) => event.viewTransition?.skipTransition(), { once: true });
    const status = formsPostingTo(flash.url)[flash.index]?.querySelector(".form-status");
    if (status) status.innerHTML = flash.html;
}

// ---- After installing an update ----
// Bloogla stops and starts again as the new version. Wait until it answers
// again (it's down for a few seconds), then reload the page.

function reloadAfterRestart() {
    const started = Date.now();
    const poll = async () => {
        try {
            const response = await fetch("/admin", { cache: "no-store" });
            if (response.ok && Date.now() - started > 4000) {
                location.reload();
                return;
            }
        } catch {
            // Still restarting.
        }
        setTimeout(poll, 1500);
    };
    setTimeout(poll, 2500);
}

// ---- Live parts: refreshed after every change, so nothing needs a reload ----
// Elements with data-live and an id (the site name in the sidebar, the counts
// above lists...) are replaced by their new version from the server.

function replaceLiveParts(doc) {
    document.title = doc.title;
    document.querySelectorAll("[data-live][id]").forEach((part) => {
        const fresh = doc.getElementById(part.id);
        if (!fresh || fresh.outerHTML === part.outerHTML) return;
        const height = part.offsetHeight;
        part.replaceWith(fresh);
        htmx.process(fresh);
        // A part that got taller or shorter moves what's below it gently.
        if (part.tagName === "DIV") changeHeight(fresh, height);
        // A count next to a menu item bounces once when it changes.
        if (fresh.classList.contains("nav-badge") && !fresh.hidden && fresh.textContent !== part.textContent) {
            fresh.classList.add("pop");
        }
    });
}

// "Undo" after moving something to the trash: its row opens up again where it
// was, found from the page as the server has it now.
function bringBackRows(doc) {
    document.querySelectorAll(".item-list[id]").forEach((list) => {
        const rows = [...(doc.getElementById(list.id)?.children ?? [])];
        // From the end, so the row that comes after it is already there.
        rows.reverse().forEach((row, i) => {
            if (document.getElementById(row.id)) return;
            const next = i > 0 ? document.getElementById(rows[i - 1].id) : null;
            const back = document.importNode(row, true);
            list.insertBefore(back, next);
            htmx.process(back);
            syncEmptyList(list);
            openUp(back);
        });
    });
}

// Only the newest answer counts: after several quick changes, an older one
// could arrive last and show old numbers.
let refreshes = 0;
async function refreshLiveParts(undone = false) {
    if (!document.querySelector("[data-live][id]")) return;
    const mine = ++refreshes;
    try {
        const response = await fetch(location.href);
        if (!response.ok) return;
        const html = await response.text();
        await afterMovement();
        if (mine !== refreshes && !undone) return;
        const doc = new DOMParser().parseFromString(html, "text/html");
        replaceLiveParts(doc);
        if (undone) bringBackRows(doc);
    } catch {
        // Offline for a moment: the parts keep their old text until the next change.
    }
}

document.addEventListener("htmx:afterRequest", (event) => {
    const { elt, xhr, successful, requestConfig } = event.detail;
    if (!successful || !xhr || requestConfig.verb === "get") return;
    if (xhr.getResponseHeader("HX-Trigger") === "reload-page") {
        // Let the button draw its check first (see "Feel" below). The answer
        // isn't put on this page, so htmx's "settled" step doesn't come:
        // start the check here.
        const button = sendingButton(elt, null, requestConfig);
        if (button) showDone(button);
        const form = elt.closest("form");
        const pause = lessMotion.matches ? 0 : 450;
        setTimeout(() => reloadWithMessage(form, xhr.responseText), pause);
        return;
    }
    if (xhr.getResponseHeader("HX-Trigger") === "restarting") {
        reloadAfterRestart();
        return;
    }
    // Errors change nothing; the media chooser only adds images.
    if (xhr.responseText.includes("alert-error") || elt.closest("#media-modal")) return;
    refreshLiveParts(xhr.getResponseHeader("HX-Trigger") === "undone");
});

// Validation and account slowdowns can return HTML messages: show them.
// A message for after a reload is shown on the new page, not this one.
document.addEventListener("htmx:beforeSwap", (event) => {
    const xhr = event.detail.xhr;
    if (xhr.getResponseHeader("HX-Trigger") === "reload-page") {
        event.detail.shouldSwap = false;
        return;
    }
    const htmlSlowdown = xhr.status === 429
        && (xhr.getResponseHeader("Content-Type") || "").startsWith("text/html");
    if (xhr.status === 422 || htmlSlowdown) {
        event.detail.shouldSwap = true;
        event.detail.isError = false;
    }
});

// ---- Light or dark: the switch at the bottom of the sidebar ----
// Each click goes device → light → dark → device. The page changes at once
// (data-scheme on <html>, see the colors at the top of style.css), and the
// choice is saved for this person, so it's the same on their other devices.

document.addEventListener("click", (event) => {
    const button = event.target.closest("[data-scheme-switch]");
    if (!button) return;
    const next = { "": "light", light: "dark", dark: "" }[button.dataset.state] ?? "";
    const root = document.documentElement;
    root.classList.add("scheme-changing");
    setTimeout(() => root.classList.remove("scheme-changing"), 350);
    if (next) root.dataset.scheme = next;
    else delete root.dataset.scheme;
    button.dataset.state = next;
    const label = button.dataset[{ "": "labelDevice", light: "labelLight", dark: "labelDark" }[next]];
    button.setAttribute("aria-label", label);
    button.title = label;
    fetch("/admin/profile/color-scheme", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({ scheme: next || "device" }),
    });
});

// ---- Password fields: an eye to show or hide what was typed ----
// Added to every password field, also ones htmx brings in later. The labels
// come from <body data-show-password data-hide-password> (translated).
// Browsers' own eyes are hidden in style.css (Edge shows one only sometimes).

const EYE = '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M21.544 11.045C21.848 11.4713 22 11.6845 22 12C22 12.3155 21.848 12.5287 21.544 12.955C20.1779 14.8706 16.6892 19 12 19C7.31078 19 3.8221 14.8706 2.45604 12.955C2.15201 12.5287 2 12.3155 2 12C2 11.6845 2.15201 11.4713 2.45604 11.045C3.8221 9.12944 7.31078 5 12 5C16.6892 5 20.1779 9.12944 21.544 11.045Z"/><path d="M15 12C15 10.3431 13.6569 9 12 9C10.3431 9 9 10.3431 9 12C9 13.6569 10.3431 15 12 15C13.6569 15 15 13.6569 15 12Z"/></svg>';
const EYE_OFF = '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M22 8C22 8 18 14 12 14C6 14 2 8 2 8"/><path d="M15 13.5L16.5 16"/><path d="M20 11L22 13"/><path d="M2 13L4 11"/><path d="M9 13.5L7.5 16"/></svg>';

function addPasswordEyes(root) {
    const labels = document.body.dataset;
    root.querySelectorAll?.('input[type="password"]:not([data-has-eye])').forEach((input) => {
        input.dataset.hasEye = "";
        const field = document.createElement("span");
        field.className = "password-field";
        input.before(field);
        field.append(input);

        const button = document.createElement("button");
        button.type = "button";
        button.className = "password-eye";
        const show = (visible) => {
            input.type = visible ? "text" : "password";
            button.innerHTML = visible ? EYE_OFF : EYE;
            button.setAttribute("aria-label", visible ? labels.hidePassword : labels.showPassword);
            button.setAttribute("aria-pressed", String(visible));
        };
        show(false);
        button.addEventListener("click", () => {
            show(input.type === "password");
            // Keep typing where you were.
            input.focus();
            const end = input.value.length;
            input.setSelectionRange(end, end);
        });
        field.append(button);
        // Never send a password as ordinary text: browsers would remember it
        // like any typed word.
        input.form?.addEventListener("submit", () => show(false));
    });
}

addPasswordEyes(document);
document.addEventListener("htmx:load", (event) => addPasswordEyes(event.target));

// ---- Feel: "no" shakes, "done" draws a check ----

// Shake an element left and right a few times (see .shake in style.css).
function shake(element) {
    element.classList.remove("shake");
    void element.offsetWidth; // Start again even if it's already shaking.
    element.classList.add("shake");
    // Not when something inside it (like the check in a button) finishes.
    const stop = (event) => {
        if (event.animationName !== "shake") return;
        element.classList.remove("shake");
        element.removeEventListener("animationend", stop);
    };
    element.addEventListener("animationend", stop);
}

// A check mark drawn as a line, so CSS can draw it stroke by stroke.
function drawnCheck(className) {
    const svgNs = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(svgNs, "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("class", className);
    svg.setAttribute("aria-hidden", "true");
    const path = document.createElementNS(svgNs, "path");
    path.setAttribute("d", "M5 14L8.5 17.5L19 6.5");
    svg.append(path);
    return svg;
}

// After saving: the button shows a check for a moment, then its label again.
function showDone(button) {
    if (button.classList.contains("is-done")) return;
    const check = drawnCheck("btn-check");
    button.append(check);
    button.classList.add("is-done");
    setTimeout(() => {
        button.classList.remove("is-done");
        check.remove();
    }, 1300);
}

// The button that sent an htmx request, if it's still on the page. A form
// with several buttons (like the bar for ticked posts) says which one was
// clicked in its submit event; otherwise it's the form's submit button.
function sendingButton(elt, target, requestConfig) {
    const clicked = requestConfig?.triggeringEvent?.submitter;
    if (clicked?.isConnected) return clicked;
    for (const root of [elt, target]) {
        if (!root || !root.isConnected) continue;
        if (root.matches("button, .btn")) return root;
        const button = (root.closest("form") || root).querySelector?.('[type="submit"]');
        if (button) return button;
    }
    return null;
}

document.addEventListener("htmx:afterSettle", (event) => {
    const { elt, target, xhr, requestConfig } = event.detail;
    if (!xhr || !requestConfig || requestConfig.verb === "get") return;
    // A card that moved on to its next step already shows what happened;
    // a check on the next step's button would say that button was used.
    if (target?.matches?.("[data-steps]") && !target.isConnected) return;
    const button = sendingButton(elt, target, requestConfig);
    // The delete confirmation closes by itself; reloads and restarts move on.
    if (!button || button.closest(".modal-overlay")) return;
    if (xhr.status === 422) {
        shake(button);
        return;
    }
    const trigger = xhr.getResponseHeader("HX-Trigger");
    const done = xhr.status >= 200 && xhr.status < 300 && !xhr.responseText.includes("alert-error");
    if (done && trigger !== "restarting" && trigger !== "reload-page") showDone(button);
});

// ---- Feedback while waiting ----
// The button that was clicked gets .is-busy until the answer is there (see
// style.css), also in ordinary forms that load a new page.

document.addEventListener("htmx:beforeRequest", (event) => {
    const { elt, requestConfig } = event.detail;
    if (requestConfig.verb !== "get") sendingButton(elt, null, requestConfig)?.classList.add("is-busy");
});
document.addEventListener("htmx:afterRequest", (event) => {
    const { elt, requestConfig } = event.detail;
    sendingButton(elt, null, requestConfig)?.classList.remove("is-busy");
});
document.addEventListener("submit", (event) => {
    if (event.defaultPrevented || !event.submitter) return;
    event.submitter.classList.add("is-busy");
});
// Coming back with the Back button shows the page as it was left.
window.addEventListener("pageshow", () => {
    document.querySelectorAll(".is-busy").forEach((button) => button.classList.remove("is-busy"));
});

// "Saved." fades away after a while; errors stay until the next try.
document.addEventListener("htmx:afterSettle", (event) => {
    event.detail.target.querySelectorAll?.(".form-status > .alert-success").forEach((alert) => {
        setTimeout(() => {
            alert.classList.add("fading");
            setTimeout(() => alert.remove(), 300);
        }, 5000);
    });
});

// ---- File buttons ----
// Choosing a file sends it right away (.file-button, hx-trigger="change").
// Forgetting the last choice lets the same file be chosen again, for example
// after correcting it.
document.addEventListener("click", (event) => {
    if (event.target.matches(".file-button input")) event.target.value = "";
});

// ---- Modals ----

// A pop-up keeps the keyboard inside while it's open (Tab and Shift+Tab go
// round its own buttons and fields) and gives the focus back to what opened
// it when it closes, so keyboard and screen reader users don't get lost.

function openModal(modal) {
    modal.returnFocus = document.activeElement;
    modal.querySelectorAll("[data-clear-on-open]").forEach((part) => (part.innerHTML = ""));
    modal.classList.add("active");
    const first = modal.querySelector("[data-modal-close], button, input");
    if (first) first.focus();
}

function closeModal(modal) {
    modal.classList.remove("active");
    const back = modal.returnFocus;
    modal.returnFocus = null;
    if (back && back.isConnected) back.focus({ preventScroll: true });
}

// What Tab can reach inside a pop-up, in order.
function focusableIn(modal) {
    return [...modal.querySelectorAll('a[href], button:not([disabled]), input:not([type="hidden"]):not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])')]
        .filter((element) => element.offsetParent !== null);
}

document.addEventListener("keydown", (event) => {
    if (event.key !== "Tab") return;
    const modal = document.querySelector(".modal-overlay.active");
    if (!modal) return;
    const stops = focusableIn(modal);
    if (stops.length === 0) return;
    const first = stops[0];
    const last = stops[stops.length - 1];
    const inside = modal.contains(document.activeElement);
    if (event.shiftKey && (document.activeElement === first || !inside)) {
        event.preventDefault();
        last.focus();
    } else if (!event.shiftKey && (document.activeElement === last || !inside)) {
        event.preventDefault();
        first.focus();
    }
});

document.addEventListener("click", (event) => {
    const opener = event.target.closest("[data-open-modal]");
    if (opener) openModal(document.getElementById(opener.dataset.openModal));

    const closer = event.target.closest("[data-modal-close]");
    if (closer) closeModal(closer.closest(".modal-overlay"));
    if (event.target.classList.contains("modal-overlay")) closeModal(event.target);
});

document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    document.querySelectorAll(".modal-overlay.active").forEach(closeModal);
});

// ---- Media picker: openMediaPicker((url, alt) => ...) ----
// Shows the pictures in Media. With { videos: true } it shows the videos
// instead, and a field for a YouTube or Vimeo address, which reaches the
// callback the same way as a chosen video's address.

let mediaPickerCallback = null;

function openMediaPicker(callback, { videos = false } = {}) {
    mediaPickerCallback = callback;
    const modal = document.getElementById("media-modal");
    const title = document.getElementById("media-modal-title");
    title.textContent = videos ? title.dataset.videos : title.dataset.images;
    htmx.ajax("GET", videos ? "/admin/media/picker?videos=1" : "/admin/media/picker", { target: "#picker-body" });
    openModal(modal);
}

document.getElementById("media-modal")?.addEventListener("submit", (event) => {
    const form = event.target.closest("[data-embed-form]");
    if (!form || !mediaPickerCallback) return;
    event.preventDefault();
    mediaPickerCallback(form.querySelector("input").value.trim(), "");
    closeModal(event.currentTarget);
});

document.getElementById("media-modal")?.addEventListener("click", (event) => {
    const item = event.target.closest(".picker-item");
    if (!item || !mediaPickerCallback) return;
    mediaPickerCallback(item.dataset.url, item.dataset.alt);
    closeModal(event.currentTarget);
});

// ---- Delete buttons, confirmed in a modal ----
// <button data-delete-url="/admin/posts/1" data-delete-target="#post-1"
//         data-confirm-title="..." data-confirm-text="..." data-delete-redirect="/admin/posts">

const confirmModal = document.getElementById("confirm-modal");
const confirmButton = document.getElementById("confirm-delete");
let deleteTrigger = null;

document.addEventListener("click", (event) => {
    const trigger = event.target.closest("[data-delete-url]");
    if (!trigger || !confirmModal) return;
    deleteTrigger = trigger;

    document.getElementById("confirm-title").textContent =
        trigger.dataset.confirmTitle || confirmModal.dataset.defaultTitle;
    document.getElementById("confirm-text").textContent =
        trigger.dataset.confirmText || confirmModal.dataset.defaultText;
    document.getElementById("confirm-error").hidden = true;

    confirmButton.setAttribute("hx-delete", trigger.dataset.deleteUrl);
    if (trigger.dataset.deleteTarget) {
        // The item closes up before it goes (see "Motion" above).
        confirmButton.setAttribute("hx-target", trigger.dataset.deleteTarget);
        confirmButton.setAttribute("hx-swap", "delete swap:260ms");
    } else {
        confirmButton.removeAttribute("hx-target");
        confirmButton.setAttribute("hx-swap", "none");
    }
    htmx.process(confirmButton);
    openModal(confirmModal);
});

document.addEventListener("htmx:afterRequest", (event) => {
    if (!confirmButton || event.detail.elt !== confirmButton) return;
    if (event.detail.successful) {
        const redirect = deleteTrigger && deleteTrigger.dataset.deleteRedirect;
        if (redirect) {
            window.skipUnloadWarning = true;
            window.location.href = redirect;
            return;
        }
        closeModal(confirmModal);
    } else {
        document.getElementById("confirm-error").hidden = false;
    }
});

// ---- Changing several posts at once ----
// <form data-bulk id="bulk-form"> holds a bar (data-bulk-bar) that shows while
// rows are ticked; each row's checkbox has form="bulk-form". The count says
// "1 selected" / "{n} selected" (data-one / data-many, translated).

function syncBulk(form) {
    const picks = [...document.querySelectorAll(`input[form="${form.id}"]`)];
    const ticked = picks.filter((pick) => pick.checked);
    picks.forEach((pick) => pick.closest("[data-item]")?.classList.toggle("selected", pick.checked));
    // The bar takes the place of "Select all" in the same row, so the list
    // below never moves.
    form.classList.toggle("has-ticked", ticked.length > 0);
    form.querySelector("[data-bulk-bar]").hidden = ticked.length === 0;
    const count = form.querySelector("[data-bulk-count]");
    count.textContent = ticked.length === 1
        ? count.dataset.one
        : count.dataset.many.replace("{n}", ticked.length);
    const all = form.querySelector("[data-bulk-all]");
    all.checked = picks.length > 0 && ticked.length === picks.length;
    all.indeterminate = ticked.length > 0 && ticked.length < picks.length;
}

document.addEventListener("change", (event) => {
    const input = event.target;
    const form = input.form?.matches("[data-bulk]") ? input.form : null;
    if (!form) return;
    if (input.matches("[data-bulk-all]")) {
        document.querySelectorAll(`input[form="${form.id}"]`).forEach((pick) => (pick.checked = input.checked));
    }
    syncBulk(form);
});

document.addEventListener("click", (event) => {
    const clear = event.target.closest("[data-bulk-clear]");
    if (!clear) return;
    document.querySelectorAll(`input[form="${clear.form.id}"]`).forEach((pick) => (pick.checked = false));
    syncBulk(clear.form);
});

// ---- "…" on a row: its actions, on touch screens ----
// With a mouse they show when the row is pointed at (see .row-menu in
// style.css); without one, this button opens them under the row.

document.addEventListener("click", (event) => {
    const button = event.target.closest("[data-row-more]");
    if (!button) return;
    const menu = button.parentElement.querySelector(".row-menu");
    const open = button.getAttribute("aria-expanded") !== "true";
    button.setAttribute("aria-expanded", String(open));
    if (open) {
        menu.classList.add("is-open");
        openUp(menu);
    } else {
        closeUp(menu, () => {
            menu.classList.remove("is-open");
            settle(menu);
        });
    }
});

// ---- htmx forms that empty themselves after saving ----
// Replies with an error message (class alert-error) keep what was typed.

document.addEventListener("htmx:afterRequest", (event) => {
    const form = event.detail.elt;
    if (!(form instanceof HTMLFormElement) || !form.hasAttribute("data-reset-on-success")) return;
    const reply = event.detail.xhr ? event.detail.xhr.responseText : "";
    if (!event.detail.successful || reply.includes("alert-error")) return;
    form.reset();
    const clear = form.dataset.clearOnSuccess;
    if (clear) document.querySelector(clear).innerHTML = "";
});

// ---- Copy buttons ----

document.addEventListener("click", async (event) => {
    const button = event.target.closest("[data-copy]");
    if (!button || button.classList.contains("is-copied")) return;
    const label = button.textContent;
    // As wide as it was, so the buttons beside it stay where they are.
    button.style.minWidth = `${button.getBoundingClientRect().width}px`;
    button.classList.add("is-copied");
    try {
        await navigator.clipboard.writeText(button.dataset.copy);
        button.textContent = button.dataset.copied || label;
        button.prepend(drawnCheck("copy-check"));
    } catch {
        button.textContent = button.dataset.copyFailed || label;
    }
    setTimeout(() => {
        button.textContent = label;
        button.style.minWidth = "";
        button.classList.remove("is-copied");
    }, 1200);
});

// ---- Selects that reload the page with a new query value ----

document.addEventListener("change", (event) => {
    const select = event.target.closest("select[data-navigate]");
    if (!select) return;
    const params = new URLSearchParams(window.location.search);
    params.set(select.dataset.navigate, select.value);
    window.location.search = params.toString();
});

// ---- Navigation: highlight the current section and its sub-pages ----

document.querySelectorAll(".nav-list .nav-item").forEach((link) => {
    const href = link.getAttribute("href");
    const path = window.location.pathname;
    const active = href === "/admin" ? path === "/admin" : path === href || path.startsWith(href + "/");
    if (active) {
        link.classList.add("active");
        link.setAttribute("aria-current", "page");
    }
});

// ---- Lists marked with data-empty-text show a message when their last item goes away ----
// The message is the list's `[data-empty-for]` element if the page has one,
// otherwise a paragraph with the data-empty-text.

function syncEmptyList(list) {
    const hasItems = list.querySelector("[data-item]") !== null;
    let message = document.querySelector(`[data-empty-for="${list.id}"]`);
    list.hidden = !hasItems;
    if (!message && !hasItems) {
        message = document.createElement("p");
        message.className = "empty-state";
        message.dataset.emptyFor = list.id;
        message.textContent = list.dataset.emptyText;
        list.after(message);
    }
    if (message) message.hidden = hasItems;
}

// Lists update however an item was added or removed (deleted, approved,
// created, or the whole list replaced after an upload).
new MutationObserver(() => {
    document.querySelectorAll("[data-empty-text][id]").forEach(syncEmptyList);
}).observe(document.body, { childList: true, subtree: true });

// ---- The menu on phones: opens and closes with the Menu button ----

const menuToggle = document.querySelector("[data-menu-toggle]");
if (menuToggle) {
    const sidebar = menuToggle.closest(".sidebar");
    const setMenu = (open) => {
        sidebar.classList.toggle("menu-open", open);
        menuToggle.setAttribute("aria-expanded", String(open));
    };
    menuToggle.addEventListener("click", () => setMenu(!sidebar.classList.contains("menu-open")));
    document.addEventListener("keydown", (event) => {
        if (event.key === "Escape" && sidebar.classList.contains("menu-open")) {
            setMenu(false);
            menuToggle.focus();
        }
    });
}

// ---- Tabs: one panel at a time (Settings, Profile) ----
// <nav data-tabs><a href="#email" data-tab="email">...</a></nav> and
// <div data-tab-panel="email">. The open tab is in the address (#email), so
// reloading or sharing the link opens it again. Without JavaScript every
// panel shows, one under the other.

const tabs = document.querySelector("[data-tabs]");
if (tabs) {
    const links = [...tabs.querySelectorAll("[data-tab]")];
    const panels = [...document.querySelectorAll("[data-tab-panel]")];
    const openTab = (name) => {
        const known = links.some((link) => link.dataset.tab === name);
        // The address may name something inside a panel, like #redirects.
        const part = known || !name ? null : document.getElementById(name);
        const current = known ? name : part?.closest("[data-tab-panel]")?.dataset.tabPanel ?? links[0].dataset.tab;
        links.forEach((link) => {
            const active = link.dataset.tab === current;
            link.classList.toggle("active", active);
            link.setAttribute("aria-selected", String(active));
            // Tab reaches only the open tab; the arrow keys move between them.
            link.tabIndex = active ? 0 : -1;
        });
        panels.forEach((panel) => (panel.hidden = panel.dataset.tabPanel !== current));
        part?.scrollIntoView();
    };
    const choose = (link) => {
        history.replaceState(null, "", "#" + link.dataset.tab);
        openTab(link.dataset.tab);
        // From now on panels rise in; the first one came with the page.
        document.body.classList.add("tab-switched");
    };
    // Screen readers announce which panel belongs to which tab.
    links.forEach((link) => {
        const panel = panels.find((p) => p.dataset.tabPanel === link.dataset.tab);
        if (!panel) return;
        link.id ||= "tab-" + link.dataset.tab;
        panel.id ||= "tab-panel-" + link.dataset.tab;
        link.setAttribute("aria-controls", panel.id);
        panel.setAttribute("role", "tabpanel");
        panel.setAttribute("aria-labelledby", link.id);
    });
    tabs.addEventListener("click", (event) => {
        const link = event.target.closest("[data-tab]");
        if (!link) return;
        event.preventDefault();
        choose(link);
    });
    // Left and right arrows (and Home, End) open the next tab, as with tabs
    // anywhere else on a computer.
    tabs.addEventListener("keydown", (event) => {
        const at = links.indexOf(event.target.closest("[data-tab]"));
        if (at < 0) return;
        const next = {
            ArrowRight: (at + 1) % links.length,
            ArrowLeft: (at - 1 + links.length) % links.length,
            Home: 0,
            End: links.length - 1,
        }[event.key];
        if (next === undefined) return;
        event.preventDefault();
        choose(links[next]);
        links[next].focus();
    });
    tabs.hidden = false;
    document.body.classList.add("has-tabs");
    openTab(location.hash.slice(1));
    window.addEventListener("hashchange", () => openTab(location.hash.slice(1)));
}
