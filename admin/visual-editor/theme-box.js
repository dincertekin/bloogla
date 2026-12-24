// A box from the site's theme ([note "Text" title="…"]) in the editor: shown
// as the theme draws it, and edited in plain fields after a click. In the
// saved Markdown it stays a shortcode.

// Read `[name "a b" key="value"]`, the way src/content/shortcodes.rs does.
export function parseBox(shortcode) {
    const [, name, rest] = /^\[([\w-]+)([\s\S]*)\]$/.exec(shortcode.trim()) || [null, "", ""];
    const texts = [];
    const settings = new Map();
    for (const [token] of rest.matchAll(/(?:"[^"]*"?|[^\s"])+/g)) {
        const setting = /^([a-z][\w-]*)=([\s\S]*)$/i.exec(token);
        const value = (setting ? setting[2] : token).replaceAll('"', "");
        if (setting) settings.set(setting[1], value);
        else if (value) texts.push(value);
    }
    return { name, texts, settings };
}

// Quotes and square brackets would end the text or the shortcode, so they're
// saved as characters that look alike.
const clean = (value) => value.replace(/\s+/g, " ").replaceAll('"', "”").replaceAll("[", "(").replaceAll("]", ")").trim();

// The other way round. Empty ones are left out; addresses need no quotes.
export function writeBox({ name, texts, settings }) {
    const parts = [name];
    for (const text of texts.map(clean)) {
        if (text) parts.push(/^(\/|https?:)[^\s=]*$/.test(text) ? text : `"${text}"`);
    }
    for (const [key, value] of settings) {
        if (clean(value)) parts.push(`${key}="${clean(value)}"`);
    }
    return `[${parts.join(" ")}]`;
}

function make(tag, className, text) {
    const element = document.createElement(tag);
    if (className) element.className = className;
    if (text) element.textContent = text;
    return element;
}

function makeButton(className, text, onClick) {
    const button = make("button", className, text);
    button.type = "button";
    button.addEventListener("click", onClick);
    return button;
}

// What ProseMirror shows for one box. `box` describes it (its name, whether
// it takes lines, its settings: see src/services/themes/boxes.rs). `tools`:
//   drawn    Map of shortcode → the theme's HTML for it
//   draw     asks the server for that HTML
//   resized  called with the element and its height before a change
//   words    { remove, done, addLine, removeLine, text }
export function boxView({ node, editor, getPos, box, tools }) {
    const { drawn, draw, resized, words } = tools;
    let shortcode = node.attrs.text;
    let open = false;

    const dom = make("div", "theme-box");
    dom.contentEditable = "false";
    dom.setAttribute("role", "group");
    dom.setAttribute("aria-label", box.label);

    // Every change is saved in the post at once, so "Save" never misses one.
    function change(parts) {
        shortcode = writeBox(parts);
        editor.view.dispatch(editor.state.tr.setNodeAttribute(getPos(), "text", shortcode));
    }

    function show() {
        open = false;
        dom.classList.remove("is-open");
        const shown = make("div", "theme-box-shown");
        // The theme's HTML, cleaned like the published post. Without it (an
        // empty box, or the server didn't answer) its text says what it is.
        const html = drawn.get(shortcode);
        if (html) shown.innerHTML = html;
        if (!shown.textContent.trim() && !shown.querySelector("img, video, iframe")) shown.textContent = box.label;
        dom.replaceChildren(shown);
    }

    // `first`: when the box appears; its fields may be open already by then.
    async function drawAndShow(first = false) {
        const wanted = shortcode;
        if (!drawn.has(wanted)) {
            const html = await draw(wanted);
            if (html !== null) drawn.set(wanted, html);
        }
        // Something else happened in the meantime.
        if (wanted === shortcode && !(first && open)) show();
    }

    // An empty line takes its place, ready for something else.
    function remove() {
        const at = getPos();
        editor.commands.insertContentAt({ from: at, to: at + 1 }, { type: "paragraph" });
        editor.commands.setTextSelection(at + 1);
        editor.view.focus();
    }

    function edit() {
        if (open || !(box.text || box.settings.length)) return;
        open = true;
        const height = dom.offsetHeight;
        const parts = parseBox(shortcode);
        if (box.text && parts.texts.length === 0) parts.texts.push("");
        dom.classList.add("is-open");

        const head = make("div", "theme-box-head");
        head.append(
            make("b", "", box.label),
            makeButton("btn btn-ghost btn-sm", words.remove, remove),
            makeButton("btn btn-primary btn-sm", words.done, done),
        );
        const fields = make("div", "theme-box-fields");
        dom.replaceChildren(head, fields);

        // A field that grows with its text. `next` is what Enter does.
        const field = (value, label, onInput, next) => {
            const input = make("textarea", "form-control");
            input.rows = 1;
            input.value = value;
            if (label) input.setAttribute("aria-label", label);
            const fit = () => {
                input.style.height = "auto";
                input.style.height = `${input.scrollHeight + 2}px`;
            };
            input.addEventListener("input", () => {
                fit();
                onInput(input.value);
            });
            input.addEventListener("keydown", (event) => {
                if (event.key !== "Enter" || event.isComposing) return;
                event.preventDefault();
                next();
            });
            requestAnimationFrame(fit);
            return input;
        };

        const lines = make("div", "theme-box-fields");
        lines.style.padding = "0";
        const drawLines = (focused = -1) => {
            lines.replaceChildren(...parts.texts.map((text, i) => {
                const row = make("div", "theme-box-line");
                const input = field(
                    text,
                    words.text.replace("{name}", box.label) + (box.lines ? ` ${i + 1}` : ""),
                    (value) => {
                        parts.texts[i] = value;
                        change(parts);
                    },
                    () => (box.lines ? addLine(i + 1) : done()),
                );
                row.append(input);
                if (box.lines && parts.texts.length > 1) {
                    const remove = makeButton("btn btn-ghost btn-sm", "×", () => {
                        const before = dom.offsetHeight;
                        parts.texts.splice(i, 1);
                        change(parts);
                        drawLines(Math.max(0, i - 1));
                        resized(dom, before);
                    });
                    remove.setAttribute("aria-label", words.removeLine);
                    remove.title = words.removeLine;
                    row.append(remove);
                }
                return row;
            }));
            lines.querySelectorAll("textarea").forEach((input) => {
                input.style.height = `${input.scrollHeight + 2}px`;
            });
            lines.querySelectorAll("textarea")[focused]?.focus({ preventScroll: true });
        };
        const addLine = (at) => {
            const before = dom.offsetHeight;
            parts.texts.splice(at, 0, "");
            drawLines(at);
            resized(dom, before);
        };
        if (box.text) {
            fields.append(lines);
            drawLines();
            if (box.lines) fields.append(makeButton("btn btn-secondary btn-sm", words.addLine, () => addLine(parts.texts.length)));
        }

        // Its settings: those the template knows, and any others written.
        const known = box.settings.map(({ name }) => name);
        const others = [...parts.settings.keys()].filter((key) => !known.includes(key)).map((name) => ({ name, label: name }));
        for (const { name, label } of [...box.settings, ...others]) {
            const row = make("label", "", label);
            const input = field(parts.settings.get(name) || "", "", (value) => {
                parts.settings.set(name, value);
                change(parts);
            }, done);
            row.append(input);
            fields.append(row);
        }

        fields.querySelectorAll("textarea").forEach((input) => {
            input.style.height = `${input.scrollHeight + 2}px`;
        });
        fields.querySelector("textarea")?.focus({ preventScroll: true });
        resized(dom, height);
    }

    async function done() {
        if (!open) return;
        // Nothing was written in it, so there's no box.
        const { texts, settings } = parseBox(shortcode);
        if (texts.length === 0 && [...settings.values()].every((value) => !value)) return remove();
        const height = dom.offsetHeight;
        await drawAndShow();
        resized(dom, height);
        // The cursor goes back to the writing, with the box selected.
        editor.commands.setNodeSelection(getPos());
        editor.view.focus();
    }

    dom.addEventListener("click", (event) => {
        // A link in the box doesn't lead away from the editor.
        if (open) return;
        event.preventDefault();
        edit();
    });
    dom.addEventListener("keydown", (event) => {
        if (!open || event.key !== "Escape") return;
        event.stopPropagation();
        done();
    });
    // Enter on a selected box (see addKeyboardShortcuts in entry.js).
    dom.addEventListener("edit-box", edit);

    drawAndShow(true);

    return {
        dom,
        // The fields belong to us, not to ProseMirror.
        stopEvent: (event) => open && dom.contains(event.target),
        ignoreMutation: () => true,
        selectNode: () => dom.classList.add("ProseMirror-selectednode"),
        deselectNode: () => dom.classList.remove("ProseMirror-selectednode"),
        update(changed) {
            if (changed.type !== node.type || parseBox(changed.attrs.text).name !== box.name) return false;
            // Changed from outside, like Undo: show what it says now.
            if (changed.attrs.text !== shortcode) {
                shortcode = changed.attrs.text;
                drawAndShow();
            }
            return true;
        },
    };
}
