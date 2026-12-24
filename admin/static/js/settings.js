// The settings page (admin/templates/settings.html): choosing the site icon,
// the email provider list and the time zone.
(() => {
    const input = document.getElementById("site_icon");
    if (!input) return;
    const preview = document.getElementById("icon-preview");
    const empty = document.getElementById("icon-empty");
    const remove = document.getElementById("icon-remove");
    const setIcon = (url) => {
        input.value = url;
        preview.src = url;
        preview.hidden = !url;
        empty.hidden = !!url;
        remove.hidden = !url;
    };
    document.getElementById("icon-choose").addEventListener("click", () => openMediaPicker(setIcon));
    remove.addEventListener("click", () => setIcon(""));
})();

// Email: choosing a provider fills in its mail server, port and security, and
// shows what kind of password it needs. "Other" shows the fields to fill in.
(() => {
    const provider = document.getElementById("smtp_provider");
    if (!provider) return;
    const host = document.getElementById("smtp_host");
    const port = document.getElementById("smtp_port");
    const security = document.getElementById("smtp_security");
    const username = document.getElementById("smtp_username");
    const from = document.getElementById("smtp_from");
    const serverFields = document.querySelectorAll("[data-server-field]");
    const hints = document.querySelectorAll("[data-provider-hint]");

    const show = (option) => {
        const known = Boolean(option.dataset.host);
        // The server details only need typing for "Other".
        serverFields.forEach((field) => (field.hidden = option.value !== "other"));
        hints.forEach((hint) => (hint.hidden = hint.dataset.providerHint !== option.dataset.hint));
        return known;
    };

    provider.addEventListener("change", () => {
        const option = provider.selectedOptions[0];
        if (show(option)) {
            host.value = option.dataset.host;
            port.value = option.dataset.port;
            security.value = option.dataset.security;
            if (!username.value && from.value) username.value = from.value;
        } else if (option.value === "other") {
            host.focus();
        }
    });

    // Start with the provider the saved mail server belongs to.
    const saved = [...provider.options].find((o) => o.dataset.host && o.dataset.host === host.value.trim());
    provider.value = saved ? saved.value : host.value.trim() ? "other" : "";
    show(provider.selectedOptions[0]);
    document.getElementById("provider-group").hidden = false;
})();

// Time zone: one click picks the one this computer uses.
(() => {
    const button = document.getElementById("timezone-detect");
    const select = document.getElementById("timezone");
    if (!button || !select) return;
    const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
    if (!zone || ![...select.options].some((o) => o.value === zone) || select.value === zone) return;
    button.hidden = false;
    button.addEventListener("click", () => {
        select.value = zone;
        select.dispatchEvent(new Event("change", { bubbles: true }));
        button.hidden = true;
    });
})();

// Updates: installing automatically only works with the daily check on.
(() => {
    const daily = document.querySelector("[data-check-daily]");
    const auto = document.querySelector("[data-install-auto]");
    if (!daily || !auto) return;
    const sync = () => {
        auto.disabled = !daily.checked;
        if (!daily.checked) auto.checked = false;
    };
    daily.addEventListener("change", sync);
    sync();
})();
