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

/** The token list kept in tokens.local.json: the same checks as the Worker's, and nothing it would drop */
export function readTokenList(text: string): TokenEntry[] {
  let list: unknown;
  try {
    list = JSON.parse(text);
  } catch {
    throw new Refusal("tokens.local.json isn't a JSON array");
  }
  if (!Array.isArray(list)) throw new Refusal("tokens.local.json isn't a JSON array");
  let out: TokenEntry[] = [];
  for (const t of list) {
    const { name, sha256, role, collector } = (t ?? {}) as Record<string, unknown>;
    const ok = typeof name === "string" && COLLECTOR_NAME.test(name) && typeof sha256 === "string" && /^[0-9a-f]{64}$/.test(sha256)
      && (role === "read" ? collector === undefined : role === "write" && collector === name);
    if (!ok) throw new Refusal(`tokens.local.json has an entry the Worker wouldn't accept: ${JSON.stringify(t)}`);
    out = withToken(out, t as TokenEntry);
  }
  return out;
}

/** The devices named on the command line: --read a,b --write c */
export function deviceArgs(args: string[]): { role: "read" | "write"; name: string }[] {
  const out: { role: "read" | "write"; name: string }[] = [];
  for (let i = 0; i < args.length; i += 2) {
    const flag = args[i];
    const names = args[i + 1];
    if ((flag !== "--read" && flag !== "--write") || !names) throw new Refusal("Name the devices as --read <name,…> --write <name,…>");
    for (const name of names.split(",").filter(Boolean)) out.push({ role: flag === "--read" ? "read" : "write", name });
  }
  return out;
}

/** Said when write tokens are added: the PC names the server ever accepts are limited */
export const NAME_NOTE = `The server accepts at most ${MAX_STORED_COLLECTORS} PC names over its lifetime and can't forget one: reuse a PC's name when you replace it, and don't use a name that identifies you`;
