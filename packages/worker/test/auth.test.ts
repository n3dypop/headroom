import assert from "node:assert/strict";
import { test } from "node:test";
import { authenticate, MAX_COLLECTORS, parseTokens, sha256Hex, type TokenEntry } from "../src/auth.ts";

const SECRET = "test-credential-0123456789";

async function entries(): Promise<TokenEntry[]> {
  return [{ name: "iphone", sha256: await sha256Hex(SECRET), role: "read" }];
}

function req(header?: string): Request {
  return new Request("https://example.test/", header === undefined ? {} : { headers: { authorization: header } });
}

test("authenticate accepts the matching bearer credential", async () => {
  const t = await entries();
  assert.equal(await authenticate(req(`Bearer ${SECRET}`), t), t[0]);
});

test("authenticate rejects a missing header", async () => {
  assert.equal(await authenticate(req(), await entries()), null);
});

test("authenticate rejects an empty credential", async () => {
  assert.equal(await authenticate(req("Bearer "), await entries()), null);
});

test("authenticate rejects too-short and wrong-scheme credentials", async () => {
  const t = await entries();
  assert.equal(await authenticate(req("Bearer short"), t), null);
  assert.equal(await authenticate(req(`Basic ${SECRET}`), t), null);
});

test("authenticate rejects a well-formed but different credential", async () => {
  assert.equal(await authenticate(req("Bearer another-credential-9876543210"), await entries()), null);
});

test("authenticate rejects everything when no tokens are configured", async () => {
  assert.equal(await authenticate(req(`Bearer ${SECRET}`), []), null);
});

test("parseTokens fails closed on missing, invalid, or non-array input", () => {
  assert.deepEqual(parseTokens(undefined), []);
  assert.deepEqual(parseTokens("not json"), []);
  assert.deepEqual(parseTokens("{}"), []);
});

test("parseTokens drops malformed entries and normalizes hashes", () => {
  const hex = "A".repeat(64);
  const out = parseTokens(
    JSON.stringify([
      null,
      "x",
      { name: "a", sha256: "zz", role: "read" },
      { name: 1, sha256: hex, role: "read" },
      { name: "w", sha256: hex, role: "write" },
      { name: "w", sha256: hex, role: "write", collector: "Bad Name" },
      { name: "x", sha256: hex, role: "admin" },
      { name: "r", sha256: hex, role: "read" },
      { name: "w", sha256: hex, role: "write", collector: "mac" },
    ]),
  );
  assert.deepEqual(out, [
    { name: "r", sha256: "a".repeat(64), role: "read" },
    { name: "w", sha256: "a".repeat(64), role: "write", collector: "mac" },
  ]);
});

test("parseTokens rejects all credentials when collectors exceed the limit", () => {
  const hex = "b".repeat(64);
  const mk = (n: number) =>
    JSON.stringify(Array.from({ length: n }, (_, i) => ({ name: `n${i}`, sha256: hex, role: "write", collector: `pc${i}` })));
  assert.equal(parseTokens(mk(MAX_COLLECTORS)).length, MAX_COLLECTORS);
  assert.deepEqual(parseTokens(mk(MAX_COLLECTORS + 1)), []);
});
