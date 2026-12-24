// Lists of links (admin/templates/links_editor.html): the site's menu, and
// the lists a theme asks for. One row per link (name and address) instead of
// typing "Name | /address" lines; those lines go into the hidden text box.
(() => {
    const template = document.getElementById("link-row");
    const places = [...document.querySelectorAll("#link-places option")];

    function start(box) {
        const text = box.querySelector("[data-links-text]");
        const rows = box.querySelector("[data-links-rows]");
        const empty = box.querySelector("[data-links-empty]");
        const add = box.querySelector("[data-links-add]");
        if (add.hidden === false) return; // started already

        const save = () => {
            // A link on its way out (see Remove below) no longer counts.
            const kept = [...rows.children].filter((row) => !row.hasAttribute("data-leaving"));
            text.value = kept
                .map((row) => {
                    // "|" separates the name from the address, so it can't be in the name.
                    const label = row.querySelector("[data-menu-label]").value.replace(/\|/g, "").trim();
                    const url = row.querySelector("[data-menu-url]").value.trim();
                    return label || url ? `${label} | ${url}` : "";
                })
                .filter(Boolean)
                .join("\n");
            empty.hidden = rows.children.length > 0;
            // Tell the page something changed (like typing in the text box would).
            text.dispatchEvent(new Event("input", { bubbles: true }));
        };

        const addRow = (label = "", url = "") => {
            const row = template.content.firstElementChild.cloneNode(true);
            row.querySelector("[data-menu-label]").value = label;
            row.querySelector("[data-menu-url]").value = url;
            rows.appendChild(row);
            empty.hidden = true;
            return row;
        };

        for (const line of text.value.split("\n")) {
            if (!line.trim()) continue;
            const [label, ...url] = line.split("|");
            addRow(label.trim(), url.join("|").trim());
        }
        text.hidden = true;
        rows.hidden = false;
        add.hidden = false;
        empty.hidden = rows.children.length > 0;

        add.addEventListener("click", () => {
            const row = addRow();
            openUp(row);
            row.querySelector("[data-menu-label]").focus();
            save();
        });

        rows.addEventListener("input", (event) => {
            // Picking one of your pages fills in its name if there's none yet.
            if (event.target.matches("[data-menu-url]")) {
                const choice = places.find((option) => option.value === event.target.value);
                const label = event.target.closest(".menu-row").querySelector("[data-menu-label]");
                if (choice && !label.value) label.value = choice.label;
            }
            save();
        });

        // Moving a link up or down: the rows glide to their new places.
        const order = (move) => glide([...rows.children], move);

        rows.addEventListener("click", (event) => {
            const button = event.target.closest("button");
            if (!button) return;
            const row = button.closest(".menu-row");
            if (button.hasAttribute("data-menu-remove")) {
                row.setAttribute("data-leaving", "");
                closeUp(row, () => {
                    row.remove();
                    empty.hidden = rows.children.length > 0;
                });
            } else if (button.dataset.menuMove === "-1" && row.previousElementSibling) {
                order(() => row.previousElementSibling.before(row));
                button.focus();
            } else if (button.dataset.menuMove === "1" && row.nextElementSibling) {
                order(() => row.nextElementSibling.after(row));
                button.focus();
            }
            save();
        });
    }

    document.querySelectorAll("[data-links]").forEach(start);
    // Saving a theme's options swaps in a fresh form.
    document.addEventListener("htmx:load", (event) => event.target.querySelectorAll?.("[data-links]").forEach(start));
})();
