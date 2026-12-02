// scripts/server.ts's decisions (server-lib.ts): the configuration it writes, what it reads from wrangler, the order of an update and
// the token list
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { parseTokens, sha256Hex, MAX_COLLECTORS, type TokenEntry } from "../src/auth.ts";
import {
  AFTER_DEPLOY_MARK,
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
  withAccount,
  withSetupMark,
  withoutSetupMark,
  upgradePlan,
  withToken,
  withoutToken,
  workersHost,
} from "../scripts/server-lib.ts";

const TEMPLATE = readFileSync(new URL("../wrangler.toml", import.meta.url), "utf8");
const ID = "0f8c3a52-6c7e-4b8e-9d4f-2a1b3c4d5e6f";

test("the configuration gets the database ID (without the placeholder's note) and the host, and nothing else changes", () => {
  assert.equal(tomlValue(TEMPLATE, "database_id"), "00000000-0000-0000-0000-000000000000");
  assert.equal(tomlValue(TEMPLATE, "ALLOWED_HOST"), "");
  const withId = setTomlValue(TEMPLATE, "database_id", ID, true);
  assert.match(withId, new RegExp(`^database_id = "${ID}"$`, "m"));
  assert.doesNotMatch(withId, /Placeholder/);
  const withHost = setTomlValue(withId, "ALLOWED_HOST", "headroom.example-1.workers.dev");
  assert.equal(tomlValue(withHost, "ALLOWED_HOST"), "headroom.example-1.workers.dev");
  // Only those two lines differ
  const diff = withHost.split("\n").filter((l, i) => l !== TEMPLATE.split("\n")[i]);
  assert.equal(diff.length, 2);
  assert.throws(() => setTomlValue(TEMPLATE, "ALLOWED_HOST", 'x" \nmain = "evil'), Refusal);
  assert.throws(() => setTomlValue(TEMPLATE, "NOT_THERE", "x"), Refusal);
});

test("the database is found by its name in wrangler's list, once", () => {
  const list = JSON.stringify([{ uuid: ID, name: "headroom" }, { uuid: "11111111-2222-3333-4444-555555555555", name: "headroom-test" }]);
  assert.equal(databaseId(list), ID);
  assert.equal(databaseId(JSON.stringify([{ uuid: ID, name: "other" }])), undefined);
  assert.throws(() => databaseId(JSON.stringify([{ uuid: ID, name: "headroom" }, { uuid: ID, name: "headroom" }])), Refusal);
  assert.throws(() => databaseId(JSON.stringify([{ uuid: "../x", name: "headroom" }])), Refusal);
  assert.throws(() => databaseId("Not logged in"), Refusal);
});

test("the host comes from the deploy's output only when it names one", () => {
  const out = "Uploaded headroom (3.1 sec)\nDeployed headroom triggers (1.2 sec)\n  https://headroom.example-1.workers.dev\n  schedule: */5 * * * *\n";
  assert.equal(workersHost(out), "headroom.example-1.workers.dev");
  assert.equal(workersHost("No workers.dev here"), undefined);
  assert.equal(workersHost(`${out}https://headroom.other.workers.dev\n`), undefined);
  assert.equal(workersHost("https://headroomx.example.workers.dev"), undefined);
});

test("the applied migrations and the secrets are read from wrangler's JSON", () => {
  const answer = JSON.stringify([{ results: [{ name: "0001_init.sql" }, { name: "0002_x.sql" }], success: true, meta: {} }]);
  assert.deepEqual(appliedMigrations(answer), ["0001_init.sql", "0002_x.sql"]);
  assert.throws(() => appliedMigrations("[]"), Refusal);
  assert.throws(() => appliedMigrations(JSON.stringify([{ results: [{ id: 1 }] }])), Refusal);
  assert.equal(hasSecret(JSON.stringify([{ name: "TOKENS", type: "secret_text" }]), "TOKENS"), true);
  assert.equal(hasSecret("[]", "TOKENS"), false);
  assert.throws(() => hasSecret("oops", "TOKENS"), Refusal);
});

test("an update applies the new migrations before the deploy, or after it when they are marked so; mixed is refused", () => {
  const m = (name: string, after = false) => ({ name, text: `-- ${name}\n${after ? "-- headroom: after-deploy\n" : ""}SELECT 1;` });
  assert.deepEqual(upgradePlan([m("0002_b.sql"), m("0001_a.sql")], ["0001_a.sql"]), { before: ["0002_b.sql"], after: [] });
  assert.deepEqual(upgradePlan([m("0001_a.sql"), m("0002_b.sql", true)], ["0001_a.sql"]), { before: [], after: ["0002_b.sql"] });
  assert.deepEqual(upgradePlan([m("0001_a.sql")], ["0001_a.sql"]), { before: [], after: [] });
  assert.throws(() => upgradePlan([m("0002_b.sql", true), m("0003_c.sql")], []), Refusal);
  assert.throws(() => upgradePlan([m("0002_b.sql"), m("0003_c.sql", true)], []), Refusal);
});

test("the repository's migrations: only the one that drops a table is marked", () => {
  const dir = new URL("../migrations/", import.meta.url);
  const marked = readdirSync(dir).filter((f) => AFTER_DEPLOY_MARK.test(readFileSync(new URL(f, dir), "utf8")));
  assert.deepEqual(marked, ["0013_drop_derived_history.sql"]);
});

test("a new token's line is what the Worker accepts, and the token is its hash's", async () => {
  const { token, entry } = await newToken("write", "win-desktop");
  assert.match(token, /^[A-Za-z0-9_-]{43}$/);
  assert.equal(entry.sha256, await sha256Hex(token));
  assert.deepEqual(parseTokens(JSON.stringify([entry])), [entry]);
  const read = await newToken("read", "iphone");
  assert.deepEqual(parseTokens(JSON.stringify([read.entry])), [read.entry]);
  await assert.rejects(newToken("read", "Has Spaces"), Refusal);
});

test("the token list: one token per name, at most the Worker's PCs, revoked by name", async () => {
  let n = 0;
  const entry = (name: string, role: "read" | "write"): TokenEntry => {
    const sha256 = (++n).toString(16).padStart(64, "0");
    return role === "write" ? { name, sha256, role, collector: name } : { name, sha256, role };
  };
  let list = withToken([], entry("iphone", "read"));
  list = withToken(list, entry("pc-1", "write"));
  assert.throws(() => withToken(list, entry("pc-1", "write")), Refusal);
  assert.throws(() => withToken(list, entry("iphone", "write")), Refusal);
  // The same token under another name: revoking one name wouldn't end it
  assert.throws(() => withToken(list, { name: "copy", sha256: list[0]!.sha256, role: "read" }), Refusal);
  for (let i = 2; i <= MAX_COLLECTORS; i++) list = withToken(list, entry(`pc-${i}`, "write"));
  assert.throws(() => withToken(list, entry("pc-17", "write")), Refusal);
  list = withToken(list, entry("view", "read"));
  assert.equal(withoutToken(list, "pc-3").some((e) => e.name === "pc-3"), false);
  assert.throws(() => withoutToken(list, "nobody"), Refusal);
  // As kept in the file, and as the Worker reads it
  assert.deepEqual(readTokenList(JSON.stringify(list)), list);
  assert.deepEqual(parseTokens(JSON.stringify(list)), list);
});

test("a kept list holding anything the Worker would drop is refused, not cleaned", () => {
  const ok = { name: "iphone", sha256: "c".repeat(64), role: "read" };
  assert.equal(readTokenList(JSON.stringify([ok])).length, 1);
  for (const bad of [
    { ...ok, sha256: "C".repeat(64) },
    { ...ok, role: "admin" },
    { name: "pc", sha256: "c".repeat(64), role: "write" },
    { name: "pc", sha256: "c".repeat(64), role: "write", collector: "other" },
    { ...ok, collector: "iphone" },
    { ...ok, name: "Has Space" },
    { ...ok, token: "a-token-kept-by-mistake" },
  ]) {
    assert.throws(() => readTokenList(JSON.stringify([bad])), Refusal, JSON.stringify(bad));
  }
  assert.throws(() => readTokenList("{}"), Refusal);
  // Refused without showing what the entry holds
  assert.throws(
    () => readTokenList(JSON.stringify([ok, { ...ok, name: "pc", token: "a-token-kept-by-mistake" }])),
    (e: Error) => e instanceof Refusal && e.message.includes("entry 2") && !e.message.includes("a-token-kept-by-mistake"),
  );
  // Only the four fields are kept
  assert.deepEqual(Object.keys(readTokenList(JSON.stringify([ok]))[0]!), ["name", "sha256", "role"]);
});

test("setup's command line names the devices by role, and the account at most once", () => {
  assert.deepEqual(setupArgs(["--read", "iphone", "--write", "win-desktop,macbook"]), {
    devices: [
      { role: "read", name: "iphone" },
      { role: "write", name: "win-desktop" },
      { role: "write", name: "macbook" },
    ],
  });
  assert.deepEqual(setupArgs(["--account", "a".repeat(32), "--read", "iphone"]), {
    devices: [{ role: "read", name: "iphone" }],
    account: "a".repeat(32),
  });
  assert.deepEqual(setupArgs([]), { devices: [] });
  assert.throws(() => setupArgs(["--read"]), Refusal);
  assert.throws(() => setupArgs(["iphone"]), Refusal);
  assert.throws(() => setupArgs(["--account", "a", "--account", "b"]), Refusal);
});

test("the account is the one named, or the only one the sign-in can use", () => {
  const a = { id: "a".repeat(32), name: "Mine" };
  const b = { id: "b".repeat(32), name: "Team" };
  const who = (...accounts: object[]) => JSON.stringify({ loggedIn: true, accounts });
  assert.deepEqual(pickAccount(who(a)), a);
  assert.deepEqual(pickAccount(who(a, b), b.id), b);
  assert.throws(() => pickAccount(who(a, b)), Refusal);
  assert.throws(() => pickAccount(who(a), b.id), Refusal);
  assert.throws(() => pickAccount(who()), Refusal);
  assert.throws(() => pickAccount(who({ id: "../x", name: "bad" })), Refusal);
  assert.throws(() => pickAccount("You are not authenticated"), Refusal);
});

test("the configuration names the account under the Worker's name, and carries the setup's mark only until it finishes", () => {
  const withId = withAccount(TEMPLATE, "c".repeat(32));
  assert.match(withId, new RegExp(`^name = "headroom"\naccount_id = "${"c".repeat(32)}"$`, "m"));
  assert.equal(tomlValue(withAccount(withId, "d".repeat(32)), "account_id"), "d".repeat(32));
  assert.throws(() => withAccount(TEMPLATE, "not-an-id"), Refusal);
  const marked = withSetupMark(withId);
  assert.equal(setupInProgress(marked), true);
  assert.equal(withSetupMark(marked), marked);
  assert.equal(setupInProgress(withoutSetupMark(marked)), false);
  assert.equal(withoutSetupMark(marked), withId);
  assert.equal(setupInProgress(TEMPLATE), false);
});

test("a store that wasn't confirmed is finished with the entries both lists hold", () => {
  const a: TokenEntry = { name: "iphone", sha256: "1".repeat(64), role: "read" };
  const b: TokenEntry = { name: "pc", sha256: "2".repeat(64), role: "write", collector: "pc" };
  const c: TokenEntry = { name: "mac", sha256: "3".repeat(64), role: "write", collector: "mac" };
  // A revoke: the revoked token doesn't come back
  assert.deepEqual(commonTokens([a, b, c], [a, c]), [a, c]);
  // An add: the new token (never shown) doesn't stay
  assert.deepEqual(commonTokens([a], [a, b]), [a]);
  // The first store of a setup
  assert.deepEqual(commonTokens([], [a, b]), []);
  // The same name with another token is not the same entry
  assert.deepEqual(commonTokens([a], [{ ...a, sha256: "4".repeat(64) }]), []);
});
