// Sets up, updates and checks the Headroom server (the Worker and its D1 database) on your Cloudflare account, and manages the
// devices' tokens. Run from the repository's root after `npx wrangler login`:
//
//   node packages/worker/scripts/server.ts setup --read iphone --write win-desktop,macbook [--account <ID>]
//   node packages/worker/scripts/server.ts tokens list | add <read|write> <name> | revoke <name> | import <file> | sync
//   node packages/worker/scripts/server.ts upgrade
//   node packages/worker/scripts/server.ts check
//
// Your values stay in packages/worker: wrangler.prod.toml (the account, the database ID and your workers.dev host; every wrangler
// command acts on that account only) and tokens.local.json (each device's name, role and the SHA-256 of its token, the same list as
// the TOKENS secret). Both are git-ignored; keep them in one place (one copy of the repository on one computer). A token is
// printed once, when it is made, and never written anywhere: give it to that device only.
import { spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { closeSync, existsSync, fsyncSync, mkdtempSync, openSync, readdirSync, readFileSync, renameSync, rmSync, writeSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { TokenEntry } from "../src/auth.ts";
import {
  NAME,
  NAME_NOTE,
  PLACEHOLDER_ID,
  Refusal,
  appliedMigrations,
  commonTokens,
  databaseId,
  hasSecret,
  newToken,
  pickAccount,
  readTokenList,
  setTomlValue,
  setupArgs,
  setupInProgress,
  tomlValue,
  upgradePlan,
  withAccount,
  withSetupMark,
  withToken,
  withoutSetupMark,
  withoutToken,
  workersHost,
} from "./server-lib.ts";

const WORKER = join(dirname(fileURLToPath(import.meta.url)), "..");
const TEMPLATE = join(WORKER, "wrangler.toml");
const PROD = join(WORKER, "wrangler.prod.toml");
const TOKENS = join(WORKER, "tokens.local.json");
/** The list to store before anything else: a store that wasn't confirmed left it (see storeTokens) */
const PENDING = join(WORKER, "tokens.pending.json");
/** Held while a command changes the server or these files: one at a time on this computer */
const LOCK = join(WORKER, "server.lock");
const MIGRATIONS = join(WORKER, "migrations");
/** The most a Cloudflare secret holds */
const SECRET_MAX_BYTES = 5 * 1024;

/** The Cloudflare account every wrangler command acts on (from wrangler.prod.toml; given to wrangler as CLOUDFLARE_ACCOUNT_ID, so a
 * sign-in to another account fails instead of acting there) */
let account: string | undefined;

/** Runs wrangler through npx in packages/worker (or `cwd`). `capture` returns its output (shown too when `show`); `input` goes to its
 * stdin (wrangler then asks nothing) */
function wrangler(args: string[], opts: { capture?: boolean; show?: boolean; input?: string; cwd?: string } = {}): string {
  const r = runWrangler(args, opts);
  if (opts.capture && opts.show) process.stdout.write(r.stdout);
  if (r.status !== 0) throw new Refusal(`wrangler ${args[0]} ${args[1] ?? ""} failed (see above)`);
  return r.stdout;
}

/** wrangler's exit status and output; stderr is captured only when `captureErrors` */
function runWrangler(
  args: string[],
  opts: { capture?: boolean; captureErrors?: boolean; input?: string; cwd?: string },
): { status: number | null; stdout: string; stderr: string } {
  const windows = process.platform === "win32";
  // npx is a .cmd file on Windows, run through the shell: arguments with spaces are quoted (none here holds a quote)
  const argv = windows ? args.map((a) => (/[\s&|<>^()]/.test(a) ? `"${a}"` : a)) : args;
  const r = spawnSync("npx", ["--yes", "wrangler", ...argv], {
    cwd: opts.cwd ?? WORKER,
    shell: windows,
    encoding: "utf8",
    input: opts.input,
    env: account ? { ...process.env, CLOUDFLARE_ACCOUNT_ID: account } : process.env,
    stdio: [opts.input !== undefined ? "pipe" : "inherit", opts.capture ? "pipe" : "inherit", opts.captureErrors ? "pipe" : "inherit"],
  });
  if (r.error) throw new Refusal(`Couldn't run npx (Node.js 24 or later is needed): ${r.error.message}`);
  return { status: r.status, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
}

/** Whether the account has a Worker named headroom (wrangler answers code 10007 for one it doesn't have) */
function workerExists(): boolean {
  const r = runWrangler(["deployments", "list", "--name", NAME, "--json"], { capture: true, captureErrors: true });
  if (r.status === 0) return true;
  if (r.stderr.includes("[code: 10007]")) return false;
  process.stderr.write(r.stderr);
  throw new Refusal(`Couldn't tell whether the account has a Worker named ${NAME} (see above)`);
}

/** Runs `fn` holding server.lock. A lock left by a run that was cut short is removed by hand */
async function locked<T>(fn: () => Promise<T>): Promise<T> {
  let fd: number;
  try {
    fd = openSync(LOCK, "wx");
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code !== "EEXIST") throw e;
    throw new Refusal(
      "Another server.ts command is running on this computer (packages/worker/server.lock). If none is (no node, npx or wrangler it started either), one was cut short: delete that file and run this again",
    );
  }
  closeSync(fd);
  try {
    return await fn();
  } finally {
    rmSync(LOCK, { force: true });
  }
}

/** wrangler.prod.toml, with the account it names taken for every wrangler command */
function prodConfig(): string {
  if (!existsSync(PROD)) throw new Refusal("packages/worker/wrangler.prod.toml is missing: run setup first");
  const config = readFileSync(PROD, "utf8");
  account = tomlValue(config, "account_id");
  if (!account) {
    throw new Refusal(
      'wrangler.prod.toml doesn\'t name the Cloudflare account: add the line account_id = "<ID>" under name = "headroom" (npx wrangler whoami shows the ID of the account the server is on)',
    );
  }
  return config;
}
const PROD_ARGS = ["-c", "wrangler.prod.toml"];

/** Written whole or not at all, and on the disk before this returns (the token list must be there before the secret changes) */
function writeAtomic(path: string, text: string): void {
  const bytes = Buffer.from(text, "utf8");
  // A name of this run's own, made new ("wx": never a file or link already there)
  const tmp = `${path}.${process.pid}.${randomBytes(6).toString("hex")}.tmp`;
  const fd = openSync(tmp, "wx", 0o600);
  try {
    try {
      // writeSync may write less than asked: the rest goes on until all of it is written (a full disk throws)
      for (let done = 0; done < bytes.length; ) done += writeSync(fd, bytes, done, bytes.length - done);
      fsyncSync(fd);
    } finally {
      closeSync(fd);
    }
    renameSync(tmp, path);
  } catch (e) {
    rmSync(tmp, { force: true });
    throw e;
  }
  if (process.platform === "win32") {
    // Node can't open a folder on Windows. Flushing the renamed file makes NTFS write its journal, which holds the rename
    const again = openSync(path, "r+");
    try {
      fsyncSync(again);
    } finally {
      closeSync(again);
    }
  }
  syncFolder(dirname(path));
}

/** The folder's entries on the disk (a rename or a removal is a change to the folder). Not on Windows, where Node can't open a
 * folder (writeAtomic flushes the renamed file there) */
function syncFolder(folder: string): void {
  if (process.platform === "win32") return;
  const fd = openSync(folder, "r");
  try {
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
}

function migrationFiles() {
  return readdirSync(MIGRATIONS)
    .filter((f) => f.endsWith(".sql"))
    .map((name) => ({ name, text: readFileSync(join(MIGRATIONS, name), "utf8") }));
}

/** The migrations the server's database has (wrangler's answer, read by appliedMigrations) */
function readApplied(): string {
  return wrangler(["d1", "execute", NAME, "--remote", "--json", "--command", "SELECT name FROM d1_migrations ORDER BY id", ...PROD_ARGS], {
    capture: true,
  });
}

function applyMigrations(): void {
  // wrangler asks before applying; answered here, since the list was decided above
  wrangler(["d1", "migrations", "apply", NAME, "--remote", ...PROD_ARGS], { input: "y\n" });
}

function deploy(): string {
  return wrangler(["deploy", ...PROD_ARGS], { capture: true, show: true });
}

/** The list the TOKENS secret holds or is about to: the one a store left unconfirmed (stored by the next command), else the kept one */
function knownTokens(): TokenEntry[] | undefined {
  return existsSync(PENDING) ? readTokenList(readFileSync(PENDING, "utf8"), "tokens.pending.json") : readTokens();
}

function readTokens(): TokenEntry[] | undefined {
  return existsSync(TOKENS) ? readTokenList(readFileSync(TOKENS, "utf8"), "tokens.local.json") : undefined;
}

const tokenFile = (list: TokenEntry[]) => JSON.stringify(list, null, 2) + "\n";

/** Stores `list` as the TOKENS secret, then keeps it in tokens.local.json. Until both are done, tokens.pending.json holds the entries
 * `before` and `list` share, and the next command stores that first (finishPending): whether the secret took `list` or not, a
 * revoked token never comes back and a new one, never shown, doesn't stay */
function storeTokens(list: TokenEntry[], before: TokenEntry[] | undefined): void {
  checkSecretSize(list);
  writeAtomic(PENDING, tokenFile(commonTokens(before ?? [], list)));
  try {
    wrangler(["secret", "put", "TOKENS", ...PROD_ARGS], { input: JSON.stringify(list) });
  } catch (e) {
    throw new Refusal(
      `${(e as Error).message}. The TOKENS secret may or may not have changed: run tokens sync (it stores a list that is right either way), then run this again`,
    );
  }
  writeAtomic(TOKENS, tokenFile(list));
  donePending(list);
}

/** Cloudflare takes a secret of up to 5 KiB: a longer list is refused here, before anything changes */
function checkSecretSize(list: TokenEntry[]): void {
  const bytes = Buffer.byteLength(JSON.stringify(list), "utf8");
  if (bytes > SECRET_MAX_BYTES) {
    throw new Refusal(
      `The token list would be ${bytes} bytes, more than a Cloudflare secret holds (${SECRET_MAX_BYTES}): revoke the tokens of devices you no longer use first`,
    );
  }
}

/** tokens.pending.json is first set to `list` (now stored), then removed: should the removal not reach the disk (Windows), the list
 * stored again later is this one */
function donePending(list: TokenEntry[]): void {
  writeAtomic(PENDING, tokenFile(list));
  rmSync(PENDING);
  syncFolder(WORKER);
}

/** Stores the list a store that wasn't confirmed left (tokens.pending.json), and keeps it. Ok(false) if there was none */
function finishPending(): boolean {
  if (!existsSync(PENDING)) return false;
  const list = readTokenList(readFileSync(PENDING, "utf8"), "tokens.pending.json");
  console.log(`A store of the token list wasn't confirmed: storing the ${list.length} entries that are right either way`);
  wrangler(["secret", "put", "TOKENS", ...PROD_ARGS], { input: JSON.stringify(list) });
  writeAtomic(TOKENS, tokenFile(list));
  donePending(list);
  return true;
}

/** The checks of docs/install.md: no token gets 401, another path 404, and a read token (when one was just made) is let in: the
 * view, or no_data while no PC has sent anything */
async function check(host: string, readToken?: string): Promise<void> {
  const get = async (path: string, token?: string) => {
    const r = await fetch(`https://${host}${path}`, { headers: token ? { Authorization: `Bearer ${token}` } : {}, redirect: "manual" });
    const body = await r.text();
    if (token && (r.status === 200 || (r.status === 404 && body.includes('"no_data"')))) return "200 or no_data";
    return String(r.status);
  };
  const results: [string, string, string][] = [
    ["/v2/view without a token", await get("/v2/view"), "401"],
    ["another path", await get("/headroom-check"), "404"],
  ];
  // The token goes only to a host that answered as Headroom's Worker does
  const looksRight = results.every(([, got, want]) => got === want);
  if (readToken && looksRight) results.push(["/v2/view with the read token", await get("/v2/view", readToken), "200 or no_data"]);
  if (readToken && !looksRight) console.log("  (the read token isn't sent: the checks without one didn't answer as expected)");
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
  const { devices, account: chosen } = setupArgs(args);
  if (devices.length === 0) throw new Refusal("Name the devices: setup --read <name,…> --write <name,…> [--account <ID>]");
  // The names, and whether the list fits a secret, before anything is made (checked again below with the list then known)
  const known = knownTokens();
  checkSecretSize((await makeTokens(devices.filter((d) => !known?.some((e) => e.name === d.name)), known ?? [])).list);

  // 1. The account and the database. A setup cut short goes on with what it wrote (marked as in progress); a server set up
  // already is left alone
  let config: string;
  if (existsSync(PROD)) {
    config = readFileSync(PROD, "utf8");
    if (!setupInProgress(config)) {
      throw new Refusal("This server is set up already (wrangler.prod.toml): use tokens, upgrade or check");
    }
    prodConfig();
    if (chosen !== undefined && chosen !== account) {
      throw new Refusal(`The setup in wrangler.prod.toml is on the account ${account}, not ${chosen}: run setup without --account to go on with it`);
    }
    console.log(`Going on with the setup in wrangler.prod.toml (account ${account})`);
  } else {
    const picked = pickAccount(wrangler(["whoami", "--json"], { capture: true }), chosen);
    account = picked.id;
    console.log(`Cloudflare account: ${picked.name} (${picked.id})`);
    // Nothing of a server already there is touched: a deploy would move its Worker onto the new database
    const mine = "If it is your Headroom server, set up wrangler.prod.toml by hand (docs/install.md, section 1) and use tokens, upgrade and check";
    if (workerExists()) throw new Refusal(`This account already has a Worker named ${NAME}. ${mine}`);
    if (databaseId(wrangler(["d1", "list", "--json"], { capture: true }))) {
      throw new Refusal(`This account already has a D1 database named ${NAME}. ${mine}`);
    }
    // Written (marked as in progress) before anything is made, so a run cut short goes on from here
    config = withSetupMark(withAccount(readFileSync(TEMPLATE, "utf8"), picked.id));
    writeAtomic(PROD, config);
    console.log("Wrote packages/worker/wrangler.prod.toml");
  }
  if (tomlValue(config, "database_id") === PLACEHOLDER_ID) {
    // The database: the one a run cut short made (none was there when the setup began), or a new one
    let id = databaseId(wrangler(["d1", "list", "--json"], { capture: true }));
    if (!id) {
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
  }
  // The names are checked before anything else is made (a list a store left unconfirmed is stored only once the host is known)
  const before = knownTokens();
  const fresh = devices.filter((d) => !before?.some((e) => e.name === d.name));
  checkSecretSize((await makeTokens(fresh, before ?? [])).list);

  // 2. The tables. A new database: nothing runs on it yet, so every migration goes before the deploy. A setup cut short after its
  // deploy: its Worker runs on the database, so new migrations go in the order their headers give, as in upgrade
  const plan = workerExists() ? upgradePlan(migrationFiles(), appliedMigrations(readApplied())) : undefined;
  if (!plan || plan.before.length) applyMigrations();
  // 3. The Worker, 4. its host
  let host = tomlValue(config, "ALLOWED_HOST");
  if (!host) {
    host = workersHost(deploy());
    if (!host) throw new Refusal("Couldn't find the Worker's workers.dev host in wrangler's output: set ALLOWED_HOST by hand (docs/install.md)");
    config = setTomlValue(config, "ALLOWED_HOST", host);
    writeAtomic(PROD, config);
    console.log(`Set ALLOWED_HOST to ${host}`);
  }
  // The host the Worker answers on, as this deploy gives it, must be ALLOWED_HOST: nothing is stored or sent for another host
  const deployedHost = workersHost(deploy());
  if (deployedHost !== host) {
    throw new Refusal(
      `ALLOWED_HOST in wrangler.prod.toml is ${host}, but this deploy gives ${deployedHost ?? "no workers.dev host"}: set ALLOWED_HOST to the Worker's host, then run setup again`,
    );
  }
  if (plan?.after.length) {
    console.log(`Applying after the deploy: ${plan.after.join(", ")}`);
    applyMigrations();
  }
  // The Worker is this one: a list a store left unconfirmed is stored now
  finishPending();
  const kept = readTokens();

  // 5, 6. The tokens
  if (kept === undefined && hasSecret(wrangler(["secret", "list", "--format", "json", ...PROD_ARGS], { capture: true }), "TOKENS")) {
    // A TOKENS list this script never kept: storing a new one would end every device's token
    throw new Refusal(
      "The Worker already has a TOKENS secret that tokens.local.json doesn't hold. Import the list you stored (tokens import <file>), then add devices with tokens add",
    );
  }
  for (const d of devices.filter((d) => !fresh.includes(d))) {
    console.log(`${d.name} has a token in the list already (if you don't have it: tokens revoke ${d.name}, then tokens add ${d.role} ${d.name})`);
  }
  const { list, made } = await makeTokens(fresh, kept ?? []);
  if (made.length > 0) {
    storeTokens(list, kept);
    showTokens(made);
  }
  writeAtomic(PROD, withoutSetupMark(readFileSync(PROD, "utf8")));

  // 7. The checks
  console.log(`\nChecking https://${host}:`);
  const readToken = made.find((m) => m.role === "read")?.token;
  await check(host, readToken);
  if (!readToken && devices.some((d) => d.role === "read")) {
    console.log("  (no read token was made in this run, so none is checked here: the widget shows whether yours is let in)");
  }
  console.log(`\nDone. The server is https://${host}. Next: set up the agent on each PC (docs/install.md, section 2).`);
}

async function tokens(args: string[]): Promise<void> {
  const [what, ...rest] = args;
  if (what === "list") {
    const list = readTokens();
    if (!list) throw new Refusal("No tokens.local.json: import the TOKENS list you stored (tokens import <file>)");
    for (const e of list) console.log(`  ${e.name} (${e.role})`);
    if (existsSync(PENDING)) console.log("A store of the list wasn't confirmed: run tokens sync");
    return;
  }
  if (what === "import") {
    const [file] = rest;
    if (rest.length !== 1 || !file) throw new Refusal("tokens import <file holding the TOKENS JSON array>");
    if (existsSync(TOKENS) || existsSync(PENDING)) throw new Refusal("tokens.local.json is already there");
    const list = readTokenList(readFileSync(file, "utf8"), "The file");
    writeAtomic(TOKENS, tokenFile(list));
    console.log(`Kept ${list.length} entries in packages/worker/tokens.local.json (the secret wasn't changed)`);
    return;
  }
  prodConfig();
  if (what === "sync") {
    if (rest.length !== 0) throw new Refusal("tokens sync");
    console.log(finishPending() ? "Done" : "Nothing to finish: the last store was confirmed");
    return;
  }
  finishPending();
  const list = readTokens();
  if (!list) {
    throw new Refusal("No tokens.local.json, so the TOKENS secret's list isn't known here: import it first (tokens import <file>)");
  }
  if (what === "add") {
    const [role, name] = rest;
    if ((role !== "read" && role !== "write") || !name || rest.length !== 2) throw new Refusal("tokens add <read|write> <name>");
    const { list: next, made } = await makeTokens([{ role, name }], list);
    storeTokens(next, list);
    showTokens(made);
    return;
  }
  if (what === "revoke") {
    const [name] = rest;
    if (rest.length !== 1 || !name) throw new Refusal("tokens revoke <name>");
    // Run again after a store that wasn't confirmed, the revoke may be done already
    if (!list.some((e) => e.name === name)) {
      console.log(`${name} has no token in the list (nothing to revoke)`);
      return;
    }
    storeTokens(withoutToken(list, name), list);
    console.log(`Revoked ${name}'s token (the Worker refuses it within a minute)`);
    return;
  }
  throw new Refusal("tokens list | add <read|write> <name> | revoke <name> | import <file> | sync");
}

async function upgrade(): Promise<void> {
  const config = prodConfig();
  if (setupInProgress(config)) throw new Refusal("The setup hasn't finished: run setup again");
  const host = tomlValue(config, "ALLOWED_HOST");
  if (!host) throw new Refusal("ALLOWED_HOST isn't set in wrangler.prod.toml: run setup");
  const plan = upgradePlan(migrationFiles(), appliedMigrations(readApplied()));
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
  if (command === "setup") return locked(() => setup(args));
  if (command === "tokens") return args[0] === "list" ? tokens(args) : locked(() => tokens(args));
  if (command === "upgrade") return locked(() => upgrade());
  if (command === "check") {
    if (!existsSync(PROD)) throw new Refusal("packages/worker/wrangler.prod.toml is missing: run setup first");
    const host = tomlValue(readFileSync(PROD, "utf8"), "ALLOWED_HOST");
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
