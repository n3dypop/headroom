// Sets up, updates and checks the Headroom server (the Worker and its D1 database) on your Cloudflare account, and manages the
// devices' tokens. Run from the repository's root after `npx wrangler login`:
//
//   node packages/worker/scripts/server.ts setup --read iphone --write win-desktop,macbook
//   node packages/worker/scripts/server.ts tokens list | add <read|write> <name> | revoke <name> | import <file>
//   node packages/worker/scripts/server.ts upgrade
//   node packages/worker/scripts/server.ts check
//
// Your values stay in packages/worker: wrangler.prod.toml (the database ID and your workers.dev host) and tokens.local.json (each
// device's name, role and the SHA-256 of its token, the same list as the TOKENS secret). Both are git-ignored. A token is printed
// once, when it is made, and never written anywhere: give it to that device only.
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { TokenEntry } from "../src/auth.ts";
import {
  NAME,
  NAME_NOTE,
  Refusal,
  appliedMigrations,
  databaseId,
  deviceArgs,
  hasSecret,
  newToken,
  readTokenList,
  setTomlValue,
  tomlValue,
  upgradePlan,
  withToken,
  withoutToken,
  workersHost,
} from "./server-lib.ts";

const WORKER = join(dirname(fileURLToPath(import.meta.url)), "..");
const TEMPLATE = join(WORKER, "wrangler.toml");
const PROD = join(WORKER, "wrangler.prod.toml");
const TOKENS = join(WORKER, "tokens.local.json");
const MIGRATIONS = join(WORKER, "migrations");
const PLACEHOLDER_ID = "00000000-0000-0000-0000-000000000000";

/** Runs wrangler through npx in packages/worker (or `cwd`). `capture` returns its output (shown too when `show`); `input` goes to its
 * stdin (wrangler then asks nothing) */
function wrangler(args: string[], opts: { capture?: boolean; show?: boolean; input?: string; cwd?: string } = {}): string {
  const windows = process.platform === "win32";
  // npx is a .cmd file on Windows, run through the shell: arguments with spaces are quoted (none here holds a quote)
  const argv = windows ? args.map((a) => (/[\s&|<>^()]/.test(a) ? `"${a}"` : a)) : args;
  const r = spawnSync("npx", ["--yes", "wrangler", ...argv], {
    cwd: opts.cwd ?? WORKER,
    shell: windows,
    encoding: "utf8",
    input: opts.input,
    stdio: [opts.input !== undefined ? "pipe" : "inherit", opts.capture ? "pipe" : "inherit", "inherit"],
  });
  if (opts.capture && opts.show) process.stdout.write(r.stdout ?? "");
  if (r.error) throw new Refusal(`Couldn't run npx (Node.js 24 or later is needed): ${r.error.message}`);
  if (r.status !== 0) throw new Refusal(`wrangler ${args[0]} ${args[1] ?? ""} failed (see above)`);
  return r.stdout ?? "";
}

const prodConfig = (): string => {
  if (!existsSync(PROD)) throw new Refusal("packages/worker/wrangler.prod.toml is missing: run setup first");
  return readFileSync(PROD, "utf8");
};
const PROD_ARGS = ["-c", "wrangler.prod.toml"];

/** Written whole or not at all */
function writeAtomic(path: string, text: string): void {
  writeFileSync(path + ".tmp", text, { mode: 0o600 });
  renameSync(path + ".tmp", path);
}

function migrationFiles() {
  return readdirSync(MIGRATIONS)
    .filter((f) => f.endsWith(".sql"))
    .map((name) => ({ name, text: readFileSync(join(MIGRATIONS, name), "utf8") }));
}

function applyMigrations(): void {
  // wrangler asks before applying; answered here, since the list was decided above
  wrangler(["d1", "migrations", "apply", NAME, "--remote", ...PROD_ARGS], { input: "y\n" });
}

function deploy(): string {
  return wrangler(["deploy", ...PROD_ARGS], { capture: true, show: true });
}

function readTokens(): TokenEntry[] | undefined {
  return existsSync(TOKENS) ? readTokenList(readFileSync(TOKENS, "utf8")) : undefined;
}

/** Stores the list as the TOKENS secret, then keeps it in tokens.local.json */
function storeTokens(list: TokenEntry[]): void {
  const json = JSON.stringify(list);
  wrangler(["secret", "put", "TOKENS", ...PROD_ARGS], { input: json });
  writeAtomic(TOKENS, JSON.stringify(list, null, 2) + "\n");
}

/** The checks of docs/install.md: no token gets 401, another path 404, and a read token (when one was just made) is let in: the
 * view, or no_data while no PC has sent anything */
async function check(host: string, readToken?: string): Promise<void> {
  const get = async (path: string, token?: string) => {
    const r = await fetch(`https://${host}${path}`, { headers: token ? { Authorization: `Bearer ${token}` } : {}, redirect: "manual" });
    const body = await r.text();
    return r.status === 404 && token && body.includes('"no_data"') ? "200 or no_data" : String(r.status);
  };
  const results: [string, string, string][] = [
    ["/v2/view without a token", await get("/v2/view"), "401"],
    ["another path", await get("/headroom-check"), "404"],
  ];
  if (readToken) {
    const got = await get("/v2/view", readToken);
    results.push(["/v2/view with the read token", got === "200" ? "200 or no_data" : got, "200 or no_data"]);
  }
  let failed = false;
  for (const [what, got, want] of results) {
    console.log(`  ${got === want ? "ok  " : "FAIL"} ${what}: ${got} (expected ${want})`);
    failed ||= got !== want;
  }
  if (failed) throw new Refusal("The server didn't answer as expected (a deploy can take a minute to reach every location: run check again)");
}

async function makeTokens(devices: { role: "read" | "write"; name: string }[], list: TokenEntry[]) {
  const made: { name: string; role: string; token: string }[] = [];
  for (const d of devices) {
    const { token, entry } = await newToken(d.role, d.name);
    list = withToken(list, entry);
    made.push({ name: d.name, role: d.role, token });
  }
  return { list, made };
}

function showTokens(made: { name: string; role: string; token: string }[]): void {
  console.log("\nTokens (each is shown only now; give it to that device only):");
  for (const m of made) console.log(`  ${m.name} (${m.role}): ${m.token}`);
  if (made.some((m) => m.role === "write")) console.log(`\n${NAME_NOTE}.`);
}

async function setup(args: string[]): Promise<void> {
  const devices = deviceArgs(args);
  if (devices.length === 0) throw new Refusal("Name the devices: setup --read <name,…> --write <name,…>");
  // Checked before anything is made
  await makeTokens(devices, readTokens() ?? []);

  console.log("Cloudflare account:");
  wrangler(["whoami"]);

  // 1. The database, made once (a run cut short picks up where it stopped)
  let config = existsSync(PROD) ? readFileSync(PROD, "utf8") : readFileSync(TEMPLATE, "utf8");
  let id = tomlValue(config, "database_id");
  if (!id || id === PLACEHOLDER_ID) {
    id = databaseId(wrangler(["d1", "list", "--json"], { capture: true }));
    if (id) {
      console.log(`Using the D1 database ${NAME} that is already there (${id})`);
    } else {
      // From an empty folder, asked nothing: wrangler would otherwise offer to write the ID into the committed wrangler.toml
      const empty = mkdtempSync(join(tmpdir(), "headroom-setup-"));
      try {
        wrangler(["d1", "create", NAME], { cwd: empty, input: "" });
      } finally {
        rmSync(empty, { recursive: true, force: true });
      }
      id = databaseId(wrangler(["d1", "list", "--json"], { capture: true }));
      if (!id) throw new Refusal("The new D1 database isn't listed");
    }
    config = setTomlValue(config, "database_id", id, true);
    writeAtomic(PROD, config);
    console.log("Wrote packages/worker/wrangler.prod.toml");
  }

  // 2. The tables, 3. the Worker, 4. its host
  applyMigrations();
  let host = tomlValue(config, "ALLOWED_HOST");
  if (!host) {
    host = workersHost(deploy());
    if (!host) throw new Refusal("Couldn't find the Worker's workers.dev host in wrangler's output: set ALLOWED_HOST by hand (docs/install.md)");
    config = setTomlValue(config, "ALLOWED_HOST", host);
    writeAtomic(PROD, config);
    console.log(`Set ALLOWED_HOST to ${host}`);
  }
  deploy();

  // 5, 6. The tokens
  const before = readTokens();
  if (before === undefined && hasSecret(wrangler(["secret", "list", "--format", "json", ...PROD_ARGS], { capture: true }), "TOKENS")) {
    // A server set up earlier has a TOKENS list this script never saw: storing a new one would end every device's token
    throw new Refusal(
      "The Worker already has a TOKENS secret that tokens.local.json doesn't hold. Import the list you stored (tokens import <file>), then add devices with tokens add",
    );
  }
  const { list, made } = await makeTokens(devices, before ?? []);
  storeTokens(list);
  showTokens(made);

  // 7. The checks
  console.log(`\nChecking https://${host}:`);
  await check(host, made.find((m) => m.role === "read")?.token);
  console.log(`\nDone. The server is https://${host}. Next: set up the agent on each PC (docs/install.md, section 2).`);
}

async function tokens(args: string[]): Promise<void> {
  const [what, ...rest] = args;
  prodConfig();
  if (what === "list") {
    const list = readTokens();
    if (!list) throw new Refusal("No tokens.local.json: import the TOKENS list you stored (tokens import <file>)");
    for (const e of list) console.log(`  ${e.name} (${e.role})`);
    return;
  }
  if (what === "import") {
    const [file] = rest;
    if (rest.length !== 1 || !file) throw new Refusal("tokens import <file holding the TOKENS JSON array>");
    if (existsSync(TOKENS)) throw new Refusal("tokens.local.json is already there");
    const list = readTokenList(readFileSync(file, "utf8"));
    writeAtomic(TOKENS, JSON.stringify(list, null, 2) + "\n");
    console.log(`Kept ${list.length} entries in packages/worker/tokens.local.json (the secret wasn't changed)`);
    return;
  }
  const list = readTokens();
  if (!list) {
    throw new Refusal("No tokens.local.json, so the TOKENS secret's list isn't known here: import it first (tokens import <file>)");
  }
  if (what === "add") {
    const [role, name] = rest;
    if ((role !== "read" && role !== "write") || !name || rest.length !== 2) throw new Refusal("tokens add <read|write> <name>");
    const { list: next, made } = await makeTokens([{ role, name }], list);
    storeTokens(next);
    showTokens(made);
    return;
  }
  if (what === "revoke") {
    const [name] = rest;
    if (rest.length !== 1 || !name) throw new Refusal("tokens revoke <name>");
    storeTokens(withoutToken(list, name));
    console.log(`Revoked ${name}'s token (the Worker refuses it within a minute)`);
    return;
  }
  throw new Refusal("tokens list | add <read|write> <name> | revoke <name> | import <file>");
}

async function upgrade(): Promise<void> {
  const host = tomlValue(prodConfig(), "ALLOWED_HOST");
  if (!host) throw new Refusal("ALLOWED_HOST isn't set in wrangler.prod.toml: run setup");
  const applied = appliedMigrations(
    wrangler(["d1", "execute", NAME, "--remote", "--json", "--command", "SELECT name FROM d1_migrations ORDER BY id", ...PROD_ARGS], {
      capture: true,
    }),
  );
  const plan = upgradePlan(migrationFiles(), applied);
  if (plan.before.length) {
    console.log(`Applying ${plan.before.join(", ")}`);
    applyMigrations();
  }
  deploy();
  if (plan.after.length) {
    console.log(`Applying after the deploy: ${plan.after.join(", ")}`);
    applyMigrations();
  }
  console.log(`\nChecking https://${host}:`);
  await check(host);
  console.log("\nDone. If the release asks for a planned stop, follow docs/install.md, section 4 instead.");
}

async function main(): Promise<void> {
  const [command, ...args] = process.argv.slice(2);
  if (command === "setup") return setup(args);
  if (command === "tokens") return tokens(args);
  if (command === "upgrade") return upgrade();
  if (command === "check") {
    const host = tomlValue(prodConfig(), "ALLOWED_HOST");
    if (!host) throw new Refusal("ALLOWED_HOST isn't set in wrangler.prod.toml: run setup");
    return check(host);
  }
  throw new Refusal("Usage: node packages/worker/scripts/server.ts setup | tokens | upgrade | check (see the top of this file)");
}

try {
  await main();
} catch (e) {
  if (!(e instanceof Refusal)) throw e;
  console.error(`\n${e.message}`);
  process.exit(1);
}
