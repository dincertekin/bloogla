// The post and page editor (admin/templates/post_editor.html): the visual
// editor and preview, formatting buttons, unsaved-text backup,
// earlier versions, images and keyboard saving.
//
// Posts are saved as Markdown from a hidden text area (#content). The visual
// editor (admin/static/js/visual-editor.js) writes into it as you type.
(() => {
    const form = document.getElementById("editor-form");
    if (!form) return;
    // Translated messages, from data-text-* attributes on the form.
    const text = {
        unsavedFrom: form.dataset.textUnsavedFrom,
        loadedVersion: form.dataset.textLoadedVersion,
        dismiss: form.dataset.textDismiss,
        rendering: form.dataset.textRendering,
        previewFailed: form.dataset.textPreviewFailed,
        linkPrompt: form.dataset.textLinkPrompt,
        contactForm: form.dataset.textContactForm,
        visualPlaceholder: form.dataset.textVisualPlaceholder,
        writingArea: form.dataset.textWritingArea,
        saved: form.dataset.textSaved,
        saveFailed: form.dataset.textSaveFailed,
        boxRemove: form.dataset.textBoxRemove,
        boxDone: form.dataset.textBoxDone,
        boxAddLine: form.dataset.textBoxAddLine,
        boxRemoveLine: form.dataset.textBoxRemoveLine,
        boxText: form.dataset.textBoxText,
    };
    const content = document.getElementById("content");
    const preview = document.getElementById("preview");
    const status = document.getElementById("status");
    let dirty = false;

    const titleField = form.querySelector("[name=title]");
    const versionField = form.querySelector("[name=version]");

    // The title is one line of text that wraps: the field grows with it.
    const fitTitle = () => {
        titleField.style.height = "auto";
        titleField.style.height = `${titleField.scrollHeight}px`;
    };
    const setTitle = (title) => {
        titleField.value = title;
        fitTitle();
    };
    titleField.addEventListener("input", () => {
        // Pasted line breaks become spaces.
        if (/[\r\n]/.test(titleField.value)) titleField.value = titleField.value.replace(/\s*[\r\n]+\s*/g, " ");
        fitTitle();
    });
    titleField.addEventListener("keydown", (event) => {
        // Enter goes on to the text (not while choosing a word in an
        // input method, like for Japanese).
        if (event.key === "Enter" && !event.isComposing) {
            event.preventDefault();
            editor.commands.focus("start");
            // That waits for the next frame; without this, the first letters
            // of someone typing on would land in the title.
            editor.view.focus();
        }
    });
    window.addEventListener("resize", fitTitle);
    document.fonts?.ready.then(fitTitle);
    fitTitle();

    // Keep a copy of unsaved text in this browser, in case the tab closes.
    // A new post gets its own address once saved, so the key is read each time.
    const draftKey = () => "bloogla:draft:" + form.getAttribute("action");
    let draftTimer = null;
    const saveDraft = () => {
        clearTimeout(draftTimer);
        draftTimer = setTimeout(() => {
            try {
                localStorage.setItem(draftKey(), JSON.stringify({
                    title: titleField.value, content: content.value, at: Date.now(),
                }));
            } catch { /* storage full or disabled */ }
        }, 800);
    };
    const clearDraft = () => {
        clearTimeout(draftTimer);
        try { localStorage.removeItem(draftKey()); } catch { }
    };

    const banner = document.getElementById("draft-banner");
    let stored = null;
    try { stored = JSON.parse(localStorage.getItem(draftKey())); } catch { }
    if (new URLSearchParams(location.search).has("saved")) {
        clearDraft();
    } else if (stored && (stored.title !== titleField.value || stored.content !== content.value)) {
        const when = new Date(stored.at).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
        document.getElementById("draft-text").textContent = text.unsavedFrom.replace("{when}", when);
        banner.hidden = false;
    }
    document.getElementById("draft-restore").addEventListener("click", () => {
        setTitle(stored.title);
        setMarkdown(stored.content);
        banner.hidden = true;
        dirty = true;
    });
    document.getElementById("draft-discard").addEventListener("click", () => {
        clearDraft();
        banner.hidden = true;
    });

    // Unsaved changes warning
    form.addEventListener("input", () => {
        dirty = true;
        saveDraft();
    });

    // Earlier versions: load into the editor; saving keeps it. (One listener
    // for all buttons, because saving replaces the list.)
    document.addEventListener("click", async (event) => {
        const button = event.target.closest("[data-revision]");
        if (!button) return;
        const response = await fetch(`/admin/posts/${form.dataset.postId}/revisions/${button.dataset.revision}`);
        if (!response.ok) return;
        const revision = await response.json();
        setTitle(revision.title);
        setMarkdown(revision.content);
        dirty = true;
        showPreview(false);
        banner.hidden = false;
        document.getElementById("draft-text").textContent =
            text.loadedVersion.replace("{date}", button.dataset.revisionLabel);
        document.getElementById("draft-restore").hidden = true;
        document.getElementById("draft-discard").textContent = text.dismiss;
        window.scrollTo({ top: 0, behavior: "smooth" });
    });
    window.addEventListener("beforeunload", (event) => {
        if (dirty && !window.skipUnloadWarning) event.preventDefault();
    });

    // Saving happens in the background: the page stays where it is, and the
    // parts that changed (message, tags, earlier versions) are refreshed from
    // the editor page the server answers with. Without JavaScript the form
    // is sent the ordinary way.
    const saveButton = form.querySelector("[type=submit]");
    const saveNote = form.querySelector("[data-save-note]");
    const noteText = saveNote.textContent;
    let saving = false;
    const showNote = (message) => {
        saveNote.textContent = message;
        clearTimeout(showNote.timer);
        showNote.timer = setTimeout(() => (saveNote.textContent = noteText), 4000);
    };
    const showError = (html) => {
        document.getElementById("save-status").innerHTML = html;
        showNote(document.getElementById("save-status").textContent.trim() || text.saveFailed);
    };
    form.addEventListener("submit", async (event) => {
        if (event.defaultPrevented) return;
        event.preventDefault();
        if (saving) return;
        saving = true;
        saveButton.classList.add("is-busy");
        try {
            const response = await fetch(form.action, {
                method: "POST",
                body: new URLSearchParams(new FormData(form)),
            });
            const page = new DOMParser().parseFromString(await response.text(), "text/html");
            const address = new URL(response.url);
            if (!response.ok || !address.searchParams.has("saved")) {
                // The editor came back with a message, like "Add a title first."
                // or that someone else saved it (then saving again goes through).
                versionField.value = page.querySelector("[name=version]")?.value ?? versionField.value;
                const message = page.getElementById("save-status");
                showError(message && message.textContent.trim()
                    ? message.innerHTML
                    : `<div class="alert alert-error" role="alert">${text.saveFailed}</div>`);
                return;
            }
            clearDraft();
            dirty = false;
            // A new post now has its own address; the server may also have
            // filled in or tidied the web address.
            const saved = page.getElementById("editor-form");
            form.setAttribute("action", saved.getAttribute("action"));
            form.dataset.postId = saved.dataset.postId;
            versionField.value = saved.querySelector("[name=version]").value;
            slugInput.value = saved.querySelector("[name=slug]").value;
            // Once published, its date stays: an empty field would mean "now"
            // again at the next save.
            const dateField = form.querySelector("[name=published_at]");
            dateField.value = saved.querySelector("[name=published_at]").value;
            showAddress();
            address.searchParams.delete("saved");
            history.replaceState(null, "", address.pathname + address.search);
            // The button's check and the note under it say "Saved.": no box.
            page.getElementById("save-status")?.replaceChildren();
            replaceLiveParts(page);
            showDone(saveButton);
            showNote(text.saved);
        } catch {
            showError(`<div class="alert alert-error" role="alert">${text.saveFailed}</div>`);
        } finally {
            saving = false;
            saveButton.classList.remove("is-busy");
        }
    });

    // Ctrl+S / Cmd+S saves
    document.addEventListener("keydown", (event) => {
        if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
            event.preventDefault();
            form.requestSubmit();
        }
    });

    // Show the address a new post will get while its title is typed
    const slugInput = form.querySelector("[name=slug]");
    const toSlug = (text) =>
        text
            .toLocaleLowerCase("tr")
            .replace(/ı/g, "i")
            .replace(/ß/g, "ss")
            .normalize("NFD")
            .replace(/[\u0300-\u036f]/g, "")
            .replace(/[^\p{L}\p{N}]+/gu, "-")
            .replace(/^-+|-+$/g, "");
    slugInput.dataset.fallback = slugInput.placeholder;
    if (!slugInput.value) {
        titleField.addEventListener("input", () => {
            slugInput.placeholder = toSlug(titleField.value) || slugInput.dataset.fallback;
            showAddress();
        });
    }

    // The address is shown as text ("Address: example.com/post/my-title Edit");
    // Edit turns it into the field, Done (or Enter) turns it back.
    const addressView = form.querySelector("[data-address-view]");
    const addressEditor = form.querySelector("[data-address-editor]");
    const addressSlug = form.querySelector("[data-address-slug]");
    const doneButton = form.querySelector("[data-address-done]");
    function showAddress() {
        const slug = toSlug(slugInput.value) || slugInput.placeholder;
        addressSlug.textContent = slug;
    }
    function editAddress(editing) {
        addressView.hidden = editing;
        addressEditor.hidden = !editing;
        doneButton.hidden = !editing;
        if (editing) slugInput.focus();
        else showAddress();
    }
    form.querySelector("[data-address-edit]").addEventListener("click", () => editAddress(true));
    doneButton.addEventListener("click", () => editAddress(false));
    slugInput.addEventListener("keydown", (event) => {
        if (event.key === "Enter") {
            event.preventDefault();
            editAddress(false);
        }
    });
    editAddress(false);

    // Tags: typing a name and pressing Enter (or a comma) ticks the tag with
    // that name, or adds a new one that's created when the post is saved.
    // (The list is looked up each time, because saving replaces it.)
    const tagInput = form.querySelector("[data-new-tag]");
    if (tagInput) {
        const addTag = () => {
            const tagList = form.querySelector("[data-tag-list]");
            const name = tagInput.value.replace(/,/g, " ").replace(/\s+/g, " ").trim();
            tagInput.value = "";
            if (!name) return;
            const same = [...tagList.querySelectorAll(".tag-chip")].find(
                (chip) => chip.textContent.trim().toLocaleLowerCase() === name.toLocaleLowerCase()
            );
            if (same) {
                same.querySelector("input").checked = true;
            } else {
                const chip = document.createElement("label");
                chip.className = "tag-chip";
                const box = document.createElement("input");
                box.type = "checkbox";
                box.name = "new_tags";
                box.value = name;
                box.checked = true;
                chip.append(box, " ", name);
                tagList.appendChild(chip);
            }
            tagList.hidden = false;
            dirty = true;
            saveDraft();
        };
        tagInput.addEventListener("keydown", (event) => {
            if (event.key === "Enter" || event.key === ",") {
                event.preventDefault();
                addTag();
            }
        });
        // A name typed but not added yet still counts when saving.
        form.addEventListener("submit", addTag, true);
    }

    // The publish date only matters when scheduling or backdating
    const dateGroup = document.getElementById("date-group");
    const syncDate = () => (dateGroup.hidden = status.value === "draft");
    status.addEventListener("change", syncDate);
    syncDate();

    const coverInput = document.getElementById("cover_image");
    const coverPreview = document.getElementById("cover-preview");
    const coverEmpty = document.getElementById("cover-empty");
    const coverRemove = document.getElementById("cover-remove");

    function setCover(url) {
        coverInput.value = url;
        coverPreview.src = url;
        coverPreview.hidden = !url;
        coverEmpty.hidden = !!url;
        coverRemove.hidden = !url;
        dirty = true;
    }
    coverRemove.addEventListener("click", () => setCover(""));

    // ---- The visual editor and the preview ----

    const formatBar = document.querySelector(".format-bar");
    const visualBox = document.getElementById("visual-editor");
    const tabs = document.querySelectorAll(".segmented [data-mode]");

    // A box from the theme as the site shows it, or null when offline.
    async function drawBox(shortcode) {
        try {
            const response = await fetch("/admin/preview", { method: "POST", body: new URLSearchParams({ content: shortcode }) });
            return response.ok ? await response.text() : null;
        } catch {
            return null;
        }
    }

    // The theme's boxes, and those in this post already drawn (posts.rs).
    const themeBoxes = JSON.parse(form.dataset.themeBoxes);

    const editor = window.BlooglaVisualEditor.create({
        element: visualBox,
        markdown: content.value,
        placeholder: text.visualPlaceholder,
        shortcodeLabels: { "contact-form": text.contactForm },
        boxes: themeBoxes.boxes,
        boxTools: {
            drawn: new Map(Object.entries(themeBoxes.drawn)),
            draw: drawBox,
            resized: changeHeight,
            words: {
                remove: text.boxRemove,
                done: text.boxDone,
                addLine: text.boxAddLine,
                removeLine: text.boxRemoveLine,
                text: text.boxText,
            },
        },
        onChange: (markdown) => {
            content.value = markdown;
            // Marks the post as changed and backs it up, like typing does.
            content.dispatchEvent(new Event("input", { bubbles: true }));
        },
    });
    // Screen readers name the writing area ("Post text"), like a labelled
    // field; the editor itself doesn't give it a name.
    editor.view.dom.setAttribute("aria-label", text.writingArea);

    // Replace the whole text (restoring a draft or an earlier version).
    function setMarkdown(markdown) {
        content.value = markdown;
        editor.commands.setContent(markdown, { contentType: "markdown", emitUpdate: false });
    }

    async function showPreview(on) {
        tabs.forEach((tab) => tab.setAttribute("aria-selected", String((tab.dataset.mode === "preview") === on)));
        visualBox.hidden = on;
        formatBar.hidden = on;
        preview.hidden = !on;
        if (!on) return;

        preview.innerHTML = `<p class="text-muted">${text.rendering}</p>`;
        const response = await fetch("/admin/preview", {
            method: "POST",
            body: new URLSearchParams({ content: content.value }),
        });
        preview.innerHTML = response.ok
            ? await response.text()
            : `<p class="error-message">${text.previewFailed}</p>`;
    }

    tabs.forEach((tab) =>
        tab.addEventListener("click", () => {
            showPreview(tab.dataset.mode === "preview");
            if (tab.dataset.mode !== "preview") editor.commands.focus();
        })
    );

    // ---- Formatting buttons ----

    const run = () => editor.chain().focus();
    const formats = {
        // Paragraph → big heading → smaller heading → paragraph
        heading: () => {
            if (editor.isActive("heading", { level: 2 })) run().setHeading({ level: 3 }).run();
            else if (editor.isActive("heading", { level: 3 })) run().setParagraph().run();
            else run().setHeading({ level: 2 }).run();
        },
        bold: () => run().toggleBold().run(),
        italic: () => run().toggleItalic().run(),
        // H₂O and mc²: one turns the other off.
        subscript: () => run().unsetSuperscript().toggleSubscript().run(),
        superscript: () => run().unsetSubscript().toggleSuperscript().run(),
        // Code inside a sentence, or a code block for several lines.
        code: () => {
            const { $from, $to, empty } = editor.state.selection;
            const block = $from.parent !== $to.parent || (empty && $from.parent.textContent === "");
            if (block || editor.isActive("codeBlock")) run().toggleCodeBlock().run();
            else run().toggleCode().run();
        },
        link: () => {
            const answer = window.prompt(text.linkPrompt, editor.getAttributes("link").href || "https://");
            if (answer === null) return editor.commands.focus();
            const url = answer.trim();
            if (!url || url === "https://") return run().extendMarkRange("link").unsetLink().run();
            if (editor.state.selection.empty && !editor.isActive("link")) {
                return run().insertContent({ type: "text", text: url, marks: [{ type: "link", attrs: { href: url } }] }).run();
            }
            run().extendMarkRange("link").setLink({ href: url }).run();
        },
        // Videos are shortcodes: [video /uploads/clip.mp4] for one from
        // Media, [youtube URL] or [vimeo URL] for the others.
        video: () =>
            openMediaPicker(
                (url) => {
                    const name = url.startsWith("/uploads/") ? "video" : /vimeo\.com/.test(url) ? "vimeo" : "youtube";
                    // After what's selected, never in its place: a video
                    // just added stays selected, and the next one must not
                    // replace it.
                    const after = editor.state.selection.to;
                    run().insertContentAt(after, { type: "shortcode", attrs: { text: `[${name} ${url}]` } }).run();
                    // No cover yet: use the YouTube video's thumbnail.
                    const youtube = url.match(/(?:youtu\.be\/|[?&]v=|\/embed\/|\/shorts\/)([\w-]{11})/);
                    if (youtube && !coverInput.value) setCover(`https://i.ytimg.com/vi/${youtube[1]}/hqdefault.jpg`);
                },
                { videos: true }
            ),
        // Asks for the heading and button text (contactFormDone adds it).
        // With a contact form selected, changes that one.
        contactForm: () => {
            const selected = editor.state.selection.node;
            const shortcode = selected?.type.name === "shortcode" ? selected.attrs.text : "";
            const current = /^\[contact-form[\s\]]/.test(shortcode) ? shortcode : "";
            for (const [field, key] of [[contactHeading, "title"], [contactButton, "button"]]) {
                field.value = current.match(new RegExp(`${key}="([^"]*)"`))?.[1] ?? field.dataset.default;
            }
            openModal(contactModal);
            contactHeading.select();
        },
        bullets: () => run().toggleBulletList().run(),
        numbers: () => run().toggleOrderedList().run(),
        quote: () => run().toggleBlockquote().run(),
        divider: () => run().setHorizontalRule().run(),
    };

    // The contact form window. Wording left as it is isn't saved, so the
    // form keeps the site's language if that changes; quotes and brackets
    // would end the shortcode, so they're left out.
    const contactModal = document.getElementById("contact-form-modal");
    const contactHeading = document.getElementById("contact-heading");
    const contactButton = document.getElementById("contact-button");
    function contactFormDone() {
        let shortcode = "[contact-form";
        for (const [field, key] of [[contactHeading, "title"], [contactButton, "button"]]) {
            const value = field.value.replace(/["[\]]/g, "").trim();
            if (value && value !== field.dataset.default) shortcode += ` ${key}="${value}"`;
        }
        closeModal(contactModal);
        // Replaces the selected contact form, if one was being changed.
        run().insertContent({ type: "shortcode", attrs: { text: `${shortcode}]` } }).run();
    }
    document.getElementById("contact-form-done").addEventListener("click", contactFormDone);
    contactModal.addEventListener("keydown", (event) => {
        if (event.key === "Enter") {
            event.preventDefault();
            contactFormDone();
        }
    });

    // Buttons show what's on at the cursor (bold, a list...).
    const pressedWhen = {
        heading: () => editor.isActive("heading"),
        bold: () => editor.isActive("bold"),
        italic: () => editor.isActive("italic"),
        subscript: () => editor.isActive("subscript"),
        superscript: () => editor.isActive("superscript"),
        code: () => editor.isActive("code") || editor.isActive("codeBlock"),
        link: () => editor.isActive("link"),
        bullets: () => editor.isActive("bulletList"),
        numbers: () => editor.isActive("orderedList"),
        quote: () => editor.isActive("blockquote"),
    };
    editor.on("transaction", () => {
        formatBar.querySelectorAll("[data-format]").forEach((button) => {
            const check = pressedWhen[button.dataset.format];
            button.setAttribute("aria-pressed", String(check !== undefined && check()));
        });
    });

    // Clicking a button keeps the cursor in the writing area, so typing goes on.
    formatBar.addEventListener("mousedown", (event) => {
        if (event.target.closest("button")) event.preventDefault();
    });

    formatBar.addEventListener("click", (event) => {
        const button = event.target.closest("[data-format]");
        if (button) formats[button.dataset.format]();
    });

    // Cmd/Ctrl+K adds a link (bold and italic are built into the editor).
    visualBox.addEventListener("keydown", (event) => {
        if ((event.ctrlKey || event.metaKey) && !event.shiftKey && event.key.toLowerCase() === "k") {
            event.preventDefault();
            formats.link();
        }
    });

    // Tooltips show ⌘ on Macs and Ctrl+ elsewhere.
    if (!/Mac|iPhone|iPad/.test(navigator.platform)) {
        formatBar.querySelectorAll("[title*='⌘']").forEach((b) => (b.title = b.title.replace("⌘", "Ctrl+")));
    }

    // "Choose" sets the cover image; "Insert image" adds one at the cursor.
    document.querySelector("[data-picker=cover]").addEventListener("click", () =>
        openMediaPicker((url) => setCover(url))
    );
    document.querySelector("[data-picker=insert]").addEventListener("click", () =>
        openMediaPicker((url, alt) => run().setImage({ src: url, alt }).run())
    );
})();
