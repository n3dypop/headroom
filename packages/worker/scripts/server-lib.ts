// What scripts/server.ts decides, kept apart from what it runs (wrangler, the network) so it can be tested.
import { webcrypto } from "node:crypto";
import { COLLECTOR_NAME, MAX_COLLECTORS, sha256Hex, type TokenEntry } from "../src/auth.ts";
import { MAX_STORED_COLLECTORS } from "../src/store.ts";

/** The D1 database and the Worker are both named this (wrangler.toml) */
export const NAME = "headroom";

/** A line of a migration's header saying it is applied after the Worker is deployed (it drops what the Worker before still uses) */
export const AFTER_DEPLOY_MARK = /^-- headroom: after-deploy\s*$/m;

export class Refusal extends Error {}

/** The value of `key = "…"` in a wrangler TOML file (the first such line), or undefined */
export function tomlValue(text: string, key: string): string | undefined {
  const m = text.match(new RegExp(`^\\s*${key}\\s*=\\s*"([^"]*)"`, "m"));
  return m?.[1];
}

/** `text` with the one line `key = "…"` set to `value`. A comment after it goes too when `dropComment` (the placeholder's note) */
export function setTomlValue(text: string, key: string, value: string, dropComment = false): string {
  if (!/^[A-Za-z0-9._:-]*$/.test(value)) throw new Refusal(`Unexpected characters in the value for ${key}: ${value}`);
  const line = new RegExp(`^(\\s*${key}\\s*=\\s*)"[^"]*"(.*)$`, "gm");
  const found = [...text.matchAll(line)].length;
  if (found !== 1) throw new Refusal(`Expected one ${key} line in the configuration, found ${found}`);
  return text.replace(line, (_all, head: string, rest: string) => `${head}"${value}"${dropComment ? "" : rest}`);
}

/** The template's database_id: setup hasn't got its database yet */
export const PLACEHOLDER_ID = "00000000-0000-0000-0000-000000000000";

/** The line wrangler.prod.toml carries while setup hasn't finished (only then may setup go on with it) */
export const SETUP_MARK = "# headroom: setup in progress (node packages/worker/scripts/server.ts setup goes on from here)";

export const setupInProgress = (text: string): boolean => text.split("\n").includes(SETUP_MARK);
export const withSetupMark = (text: string): string => (setupInProgress(text) ? text : `${SETUP_MARK}\n${text}`);
export const withoutSetupMark = (text: string): string => text.split("\n").filter((l) => l !== SETUP_MARK).join("\n");

/** `text` with `account_id = "<id>"` after the Worker's name: every wrangler command then acts on that account only */
export function withAccount(text: string, id: string): string {
  if (!/^[0-9a-f]{32}$/.test(id)) throw new Refusal(`Not a Cloudflare account ID: ${id}`);
  if (tomlValue(text, "account_id") !== undefined) return setTomlValue(text, "account_id", id);
  const name = /^name = "headroom"$/m;
  if (!name.test(text)) throw new Refusal("Expected the line name = \"headroom\" in the configuration");
  return text.replace(name, (line) => `${line}\naccount_id = "${id}"`);
}

/** The account setup works on, from `wrangler whoami --json`'s answer: the one named by --account, or the only one */
export function pickAccount(whoamiJson: string, chosen?: string): { id: string; name: string } {
  let answer: unknown;
  try {
    answer = JSON.parse(whoamiJson);
  } catch {
    throw new Refusal("Couldn't read wrangler whoami's answer: sign in with npx wrangler login");
  }
  const raw = (answer as Record<string, unknown> | null)?.accounts;
  if (!Array.isArray(raw)) throw new Refusal("Couldn't read the Cloudflare accounts: sign in with npx wrangler login");
  const accounts = raw.flatMap((a) => {
    const { id, name } = (a ?? {}) as Record<string, unknown>;
    return typeof id === "string" && /^[0-9a-f]{32}$/.test(id) ? [{ id, name: typeof name === "string" ? name : id }] : [];
  });
  const list = accounts.map((a) => `  ${a.name}: ${a.id}`).join("\n");
  if (chosen !== undefined) {
    const found = accounts.find((a) => a.id === chosen);
    if (!found) throw new Refusal(`The account ${chosen} isn't one this sign-in can use:\n${list}`);
    return found;
  }
  const [only] = accounts;
  if (accounts.length !== 1 || !only) {
    throw new Refusal(`Name the Cloudflare account with --account <ID> (this sign-in can use ${accounts.length}):\n${list}`);
  }
  return only;
}

/** The ID of the D1 database named `name` in `wrangler d1 list --json`'s answer, or undefined */
export function databaseId(listJson: string, name = NAME): string | undefined {
  let list: unknown;
  try {
    list = JSON.parse(listJson);
  } catch {
    throw new Refusal("Couldn't read the list of D1 databases");
  }
  if (!Array.isArray(list)) throw new Refusal("Couldn't read the list of D1 databases");
  const found = list.filter((d) => typeof d === "object" && d !== null && (d as Record<string, unknown>).name === name);
  if (found.length > 1) throw new Refusal(`More than one D1 database is named ${name}`);
  const id = (found[0] as Record<string, unknown> | undefined)?.uuid;
  if (found.length === 1 && (typeof id !== "string" || !/^[0-9a-f-]{36}$/.test(id))) throw new Refusal("Unexpected D1 database ID");
  return id as string | undefined;
}

/** The workers.dev host `wrangler deploy` printed for the Worker named `name` */
export function workersHost(deployOutput: string, name = NAME): string | undefined {
  const hosts = new Set([...deployOutput.matchAll(new RegExp(`https://(${name}\\.[a-z0-9-]+\\.workers\\.dev)\\b`, "g"))].map((m) => m[1]));
  return hosts.size === 1 ? [...hosts][0] : undefined;
}

/** The names of the migrations applied, from `wrangler d1 execute --json` over the d1_migrations table */
export function appliedMigrations(executeJson: string): string[] {
  let answer: unknown;
  try {
    answer = JSON.parse(executeJson);
  } catch {
    throw new Refusal("Couldn't read the applied migrations");
  }
  const results = Array.isArray(answer) ? (answer[0] as Record<string, unknown> | undefined)?.results : undefined;
  if (!Array.isArray(results)) throw new Refusal("Couldn't read the applied migrations");
  return results.map((r) => {
    const name = (r as Record<string, unknown>)?.name;
    if (typeof name !== "string") throw new Refusal("Couldn't read the applied migrations");
    return name;
  });
}

export interface Migration {
  name: string;
  text: string;
}

/** The order of an update: the migrations not applied yet go before the deploy, or after it when they are marked so. A mark on one
 * that a later one (not marked) follows can't be kept (wrangler applies them in order): refused, to be done by hand */
export function upgradePlan(files: Migration[], applied: string[]): { before: string[]; after: string[] } {
  const done = new Set(applied);
  const pending = [...files].sort((a, b) => a.name.localeCompare(b.name)).filter((m) => !done.has(m.name));
  const after = pending.filter((m) => AFTER_DEPLOY_MARK.test(m.text));
  if (after.length === 0) return { before: pending.map((m) => m.name), after: [] };
  if (after.length !== pending.length) {
    throw new Refusal(
      `Migrations to apply before the deploy and after it are mixed (${pending.map((m) => m.name).join(", ")}). Apply and deploy them by hand in the order their headers give (docs/install.md, section 4)`,
    );
  }
  return { before: [], after: after.map((m) => m.name) };
}

/** Whether `wrangler secret list --format json`'s answer names `name` */
export function hasSecret(listJson: string, name: string): boolean {
  let list: unknown;
  try {
    list = JSON.parse(listJson);
  } catch {
    throw new Refusal("Couldn't read the Worker's list of secrets");
  }
  if (!Array.isArray(list)) throw new Refusal("Couldn't read the Worker's list of secrets");
  return list.some((s) => typeof s === "object" && s !== null && (s as Record<string, unknown>).name === name);
}

/** A new token and its line for the TOKENS array (the token itself is never kept) */
export async function newToken(role: "read" | "write", name: string): Promise<{ token: string; entry: TokenEntry }> {
  if (!COLLECTOR_NAME.test(name)) throw new Refusal(`Not a usable name: ${name} (lowercase letters, digits and -, up to 32)`);
  const token = Buffer.from(webcrypto.getRandomValues(new Uint8Array(32))).toString("base64url");
  const sha256 = await sha256Hex(token);
  return { token, entry: role === "write" ? { name, sha256, role, collector: name } : { name, sha256, role } };
}

/** The list with `entry` added: names are one per device, and the writing PCs stay within what the Worker accepts */
export function withToken(list: TokenEntry[], entry: TokenEntry): TokenEntry[] {
  if (list.some((e) => e.name === entry.name)) {
    throw new Refusal(`${entry.name} already has a token. To give it a new one, revoke it first`);
  }
  // One token, one entry: revoking a name must end its token
  if (list.some((e) => e.sha256 === entry.sha256)) throw new Refusal(`${entry.name}'s token is already in the list under another name`);
  const next = [...list, entry];
  const writers = new Set(next.flatMap((e) => (e.role === "write" ? [e.collector] : [])));
  if (writers.size > MAX_COLLECTORS) {
    throw new Refusal(`At most ${MAX_COLLECTORS} PCs may have write tokens (with more, the Worker refuses every token)`);
  }
  return next;
}

/** The list without `name`'s token */
export function withoutToken(list: TokenEntry[], name: string): TokenEntry[] {
  if (!list.some((e) => e.name === name)) throw new Refusal(`No token is named ${name}`);
  return list.filter((e) => e.name !== name);
}

/** The entries both lists hold. While a store of `next` over `before` hasn't been confirmed, the secret holds one or the other: storing
 * these is right either way (a revoked token never comes back, and a new token, never shown, doesn't stay) */
export function commonTokens(before: TokenEntry[], next: TokenEntry[]): TokenEntry[] {
  return before.filter((e) => next.some((n) => n.name === e.name && n.sha256 === e.sha256 && n.role === e.role));
}

/** A token list (tokens.local.json, or one imported): the same checks as the Worker's, nothing it would drop and nothing else (an
 * entry with any other field, such as a token, is refused). Messages name an entry by its place, never its contents */
export function readTokenList(text: string, what = "The token list"): TokenEntry[] {
  let list: unknown;
  try {
    list = JSON.parse(text);
  } catch {
    throw new Refusal(`${what} isn't a JSON array`);
  }
  if (!Array.isArray(list)) throw new Refusal(`${what} isn't a JSON array`);
  let out: TokenEntry[] = [];
  list.forEach((t, i) => {
    const fields = typeof t === "object" && t !== null && !Array.isArray(t) ? (t as Record<string, unknown>) : {};
    const { name, sha256, role, collector } = fields;
    const known = Object.keys(fields).every((k) => ["name", "sha256", "role", "collector"].includes(k));
    const ok = known && typeof name === "string" && COLLECTOR_NAME.test(name) && typeof sha256 === "string"
      && /^[0-9a-f]{64}$/.test(sha256) && (role === "read" ? collector === undefined : role === "write" && collector === name);
    if (!ok || typeof name !== "string" || typeof sha256 !== "string") {
      throw new Refusal(`${what}: entry ${i + 1} isn't one the Worker accepts as is (fields name, sha256, role and, for write, collector equal to the name; nothing else)`);
    }
    const entry: TokenEntry = role === "write" ? { name, sha256, role, collector: name } : { name, sha256, role: "read" };
    out = withToken(out, entry);
  });
  return out;
}

/** setup's command line: the devices (--read a,b --write c) and the account (--account <ID>) */
export function setupArgs(args: string[]): { devices: { role: "read" | "write"; name: string }[]; account?: string } {
  const devices: { role: "read" | "write"; name: string }[] = [];
  let account: string | undefined;
  for (let i = 0; i < args.length; i += 2) {
    const flag = args[i];
    const value = args[i + 1];
    if (flag === "--account" && value && account === undefined) {
      account = value;
      continue;
    }
    if ((flag !== "--read" && flag !== "--write") || !value) {
      throw new Refusal("setup --read <name,…> --write <name,…> [--account <ID>]");
    }
    for (const name of value.split(",").filter(Boolean)) devices.push({ role: flag === "--read" ? "read" : "write", name });
  }
  return account === undefined ? { devices } : { devices, account };
}

/** Said when write tokens are added: the PC names the server ever accepts are limited */
export const NAME_NOTE = `The server accepts at most ${MAX_STORED_COLLECTORS} PC names over its lifetime and can't forget one: reuse a PC's name when you replace it, and don't use a name that identifies you`;
