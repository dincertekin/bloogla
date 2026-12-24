// Starts a new Bloogla in a temporary folder, for the tests in this folder.
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

// Files run side by side, each with a site of its own.
const PORT = Number(process.env.BLOOGLA_TEST_PORT || 18473) + Number(process.env.TEST_PARALLEL_INDEX || 0);
const PROGRAM = path.resolve(__dirname, "../target/debug/bloogla" + (process.platform === "win32" ? ".exe" : ""));

const address = `http://localhost:${PORT}`;
const owner = { email: "owner@example.com", password: "Correct-Horse-9-Battery" };

// Gives back the setup link it prints, and `stop` to end it and delete its folder.
async function start() {
    const folder = fs.mkdtempSync(path.join(os.tmpdir(), "bloogla-browser-test-"));
    const server = spawn(PROGRAM, [], {
        cwd: folder,
        env: { ...process.env, BLOOGLA_HOST: "127.0.0.1", BLOOGLA_PORT: PORT, BLOOGLA_BASE_URL: address },
    });
    const ended = new Promise((resolve) => server.once("exit", resolve));
    const stop = async () => {
        server.kill();
        await ended;
        fs.rmSync(folder, { recursive: true, force: true });
    };

    const setupLink = await new Promise((resolve, reject) => {
        let printed = "";
        const read = (text) => {
            printed += text;
            const link = printed.match(/http\S+\/setup\?code=\w+/);
            if (link) resolve(link[0]);
        };
        server.stdout.on("data", read);
        server.stderr.on("data", read);
        server.once("error", reject);
        server.once("exit", () => reject(new Error(`Bloogla stopped:\n${printed}`)));
        setTimeout(() => reject(new Error(`No setup link after 20 seconds:\n${printed}`)), 20_000).unref();
    });
    // The link is printed a moment before the site answers.
    while (!(await fetch(`${address}/health`).catch(() => null))?.ok) {
        await new Promise((resolve) => setTimeout(resolve, 100));
    }
    return { setupLink, stop };
}

module.exports = { start, address, owner };
