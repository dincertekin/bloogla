// The Dashboard's Customize button: move the boxes (drag a box by its
// handle, or focus the handle and press the arrow keys) and untick the ones
// you don't need. Each change is saved for this person at once
// (POST /admin/dashboard/layout), so it looks the same on every device.

(() => {
    const openButton = document.querySelector("[data-dashboard-customize]");
    const panel = document.getElementById("dashboard-customize");
    const list = document.querySelector("[data-dashboard-sections]");
    if (!openButton || !panel || !list) return;

    const status = panel.querySelector(".dashboard-customize-status");
    const announcer = document.querySelector("[data-dashboard-announce]");
    const boxes = () => [...list.querySelectorAll("[data-section]")];
    const shownBoxes = () => boxes().filter((box) => !box.hidden);

    // ---- Opening and closing ----

    function setCustomizing(on) {
        if (on) {
            panel.hidden = false;
            openUp(panel);
        } else {
            closeUp(panel, () => {
                panel.hidden = true;
                settle(panel);
            });
        }
        openButton.setAttribute("aria-expanded", String(on));
        list.classList.toggle("is-customizing", on);
        list.querySelectorAll("[data-section-handle]").forEach((handle) => {
            handle.hidden = !on;
        });
        if (on) {
            panel.querySelector("input")?.focus();
        } else {
            openButton.focus();
        }
    }

    openButton.addEventListener("click", () => setCustomizing(openButton.getAttribute("aria-expanded") !== "true"));
    panel.querySelector("[data-dashboard-done]").addEventListener("click", () => setCustomizing(false));
    panel.addEventListener("keydown", (event) => {
        if (event.key === "Escape") setCustomizing(false);
    });

    // ---- Saving: the boxes in order, hidden ones with a "-" ----

    async function save() {
        const layout = boxes()
            .map((box) => (box.hidden ? "-" : "") + box.dataset.section)
            .join(",");
        status.replaceChildren();
        try {
            const response = await fetch("/admin/dashboard/layout", {
                method: "POST",
                headers: { "Content-Type": "application/x-www-form-urlencoded" },
                body: new URLSearchParams({ layout }),
            });
            if (!response.ok) throw new Error(String(response.status));
        } catch {
            const message = document.createElement("div");
            message.className = "alert alert-error";
            message.textContent = panel.dataset.textFailed;
            status.append(message);
        }
    }

    // ---- Showing and hiding boxes ----

    panel.querySelectorAll("[data-section-toggle]").forEach((checkbox) => {
        checkbox.addEventListener("change", () => {
            const box = list.querySelector(`[data-section="${checkbox.dataset.sectionToggle}"]`);
            if (!box) return;
            glide(shownBoxes(), () => (box.hidden = !checkbox.checked));
            save();
        });
    });

    // ---- Moving with the keyboard ----

    // Tells screen reader users where the box is now: "Most read: position 2 of 4".
    function announce(box) {
        const shown = shownBoxes();
        announcer.textContent = panel.dataset.textPosition
            .replace("{name}", box.dataset.name)
            .replace("{n}", String(shown.indexOf(box) + 1))
            .replace("{total}", String(shown.length));
    }

    // ---- Moving with the keyboard ----

    list.addEventListener("keydown", (event) => {
        const handle = event.target.closest("[data-section-handle]");
        if (!handle || !["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(event.key)) return;
        event.preventDefault();
        const box = handle.closest("[data-section]");
        const shown = shownBoxes();
        const index = shown.indexOf(box);
        const earlier = event.key === "ArrowUp" || event.key === "ArrowLeft";
        if ((earlier && index === 0) || (!earlier && index === shown.length - 1)) return;
        glide(shown, () => {
            if (earlier) {
                list.insertBefore(box, shown[index - 1]);
            } else {
                shown[index + 1].after(box);
            }
        });
        // Moving an element can take the focus away from it.
        handle.focus();
        announce(box);
        save();
    });

    // ---- Moving with a mouse or a finger ----
    // The box follows the pointer; the others slide out of its way as it
    // comes over them. Letting go settles it into its new place.

    // Where a box lies on the page, not counting a movement it's in.
    function restingPlace(box) {
        const corner = list.getBoundingClientRect();
        return {
            left: corner.left + window.scrollX + box.offsetLeft,
            top: corner.top + window.scrollY + box.offsetTop,
            width: box.offsetWidth,
            height: box.offsetHeight,
        };
    }

    list.addEventListener("pointerdown", (event) => {
        const handle = event.target.closest("[data-section-handle]");
        if (!handle || event.button !== 0) return;
        event.preventDefault();
        const box = handle.closest("[data-section]");
        const before = boxes().map((b) => b.dataset.section).join();
        const pointer = event.pointerId;
        // How far from the box's corner the pointer took hold of it.
        const start = restingPlace(box);
        const grip = { x: event.pageX - start.left, y: event.pageY - start.top };
        let last = { x: event.clientX, y: event.clientY };
        // The box it just changed places with. It has to leave that one
        // before they can change back, or they'd flicker to and fro.
        let changedWith = null;
        box.classList.add("is-dragging");
        list.classList.add("is-sorting");

        function follow() {
            const place = restingPlace(box);
            const x = last.x + window.scrollX - grip.x - place.left;
            const y = last.y + window.scrollY - grip.y - place.top;
            box.style.transform = `translate(${x}px, ${y}px)`;
        }

        function boxUnderPointer(others) {
            const x = last.x + window.scrollX;
            const y = last.y + window.scrollY;
            return others.find((other) => {
                const place = restingPlace(other);
                return x >= place.left && x < place.left + place.width && y >= place.top && y < place.top + place.height;
            });
        }

        // Followed on the whole page, not on the handle: moving the box
        // takes it out of the page for an instant, and the handle would
        // miss the moment the button is released.
        const move = (moveEvent) => {
            if (moveEvent.pointerId !== pointer) return;
            last = { x: moveEvent.clientX, y: moveEvent.clientY };
            // Near the top or bottom of the window, the page scrolls along.
            const edge = 60;
            if (last.y < edge) window.scrollBy(0, -12);
            if (last.y > window.innerHeight - edge) window.scrollBy(0, 12);

            const shown = shownBoxes();
            const others = shown.filter((other) => other !== box);
            const over = boxUnderPointer(others);
            if (over && over !== changedWith) {
                const earlier = shown.indexOf(over) < shown.indexOf(box);
                glide(others, () => (earlier ? over.before(box) : over.after(box)));
            }
            changedWith = boxUnderPointer(others) || null;
            follow();
        };
        const keepUnderPointer = () => follow();

        const stop = (stopEvent) => {
            if (stopEvent.pointerId !== pointer) return;
            document.removeEventListener("pointermove", move);
            document.removeEventListener("pointerup", stop);
            document.removeEventListener("pointercancel", stop);
            window.removeEventListener("scroll", keepUnderPointer);
            list.classList.remove("is-sorting");

            // Settle: from under the pointer into its place.
            const offset = box.style.transform;
            box.style.transform = "";
            const settled = () => box.classList.remove("is-dragging");
            if (lessMotion.matches || !offset) {
                settled();
            } else {
                box.animate([{ transform: offset }, { transform: "none" }], {
                    duration: 180,
                    easing: "cubic-bezier(0.2, 0, 0, 1)",
                }).finished.then(settled, settled);
            }
            if (boxes().map((b) => b.dataset.section).join() !== before) {
                announce(box);
                save();
            }
        };
        document.addEventListener("pointermove", move);
        document.addEventListener("pointerup", stop);
        document.addEventListener("pointercancel", stop);
        window.addEventListener("scroll", keepUnderPointer, { passive: true });
    });
})();
