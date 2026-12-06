import assert from "node:assert/strict";
import { test } from "node:test";
import { authenticate, MAX_COLLECTORS, parseTokens, sha256Hex, type TokenEntry } from "../src/auth.ts";

const HASH_A = "a".repeat(64);
const HASH_B = "B".repeat(64);

test("parseTokens: malformed JSON fails closed with no credentials", () => {
  assert.deepEqual(parseTokens("{not json"), []);
  assert.deepEqual(parseTokens("[{\"name\":"), []);
});

test("parseTokens: undefined or a non-array value yields no credentials", () => {
  assert.deepEqual(parseTokens(undefined), []);
  assert.deepEqual(parseTokens("{\"name\":\"x\"}"), []);
  assert.deepEqual(parseTokens("null"), []);
});

test("parseTokens: keeps valid read/write entries, lowercases the hash, and drops entries with unknown or incomplete roles", () => {
  const raw = JSON.stringify([
    { name: "iphone", sha256: HASH_A, role: "read" },
    { name: "mac", sha256: HASH_B, role: "write", collector: "mac" },
    { name: "admin", sha256: HASH_A, role: "admin" },
    { name: "nocollector", sha256: HASH_A, role: "write" },
    { name: "badcollector", sha256: HASH_A, role: "write", collector: "Bad_Name" },
    { name: "shorthash", sha256: "abc", role: "read" },
    { sha256: HASH_A, role: "read" },
    null,
    "string",
  ]);
  assert.deepEqual(parseTokens(raw), [
    { name: "iphone", sha256: HASH_A, role: "read" },
    { name: "mac", sha256: "b".repeat(64), role: "write", collector: "mac" },
  ]);
});

test("parseTokens: more writing collectors than the limit rejects every credential", () => {
  const writers = (n: number) => Array.from({ length: n }, (_, i) => ({ name: `pc${i}`, sha256: HASH_A, role: "write", collector: `pc${i}` }));
  assert.equal(parseTokens(JSON.stringify(writers(MAX_COLLECTORS))).length, MAX_COLLECTORS);
  assert.deepEqual(parseTokens(JSON.stringify(writers(MAX_COLLECTORS + 1))), []);
});

const SECRET = "synthetic-test-credential-0123456789";

async function entries(): Promise<TokenEntry[]> {
  return [{ name: "phone", sha256: await sha256Hex(SECRET), role: "read" }];
}

const request = (authorization?: string) =>
  new Request("https://example.invalid/api", authorization === undefined ? {} : { headers: { authorization } });

test("authenticate: a request without a credential is unauthenticated", async () => {
  assert.equal(await authenticate(request(), await entries()), null);
  assert.equal(await authenticate(request("Basic abc"), await entries()), null);
});

test("authenticate: a same-length credential differing by one character is rejected", async () => {
  const tampered = SECRET.slice(0, -1) + (SECRET.endsWith("9") ? "8" : "9");
  assert.equal(tampered.length, SECRET.length);
  assert.equal(await authenticate(request(`Bearer ${tampered}`), await entries()), null);
});

test("authenticate: a proper prefix is rejected while the full credential succeeds", async () => {
  const tokens = await entries();
  assert.equal(await authenticate(request(`Bearer ${SECRET.slice(0, 20)}`), tokens), null);
  assert.deepEqual(await authenticate(request(`Bearer ${SECRET}`), tokens), tokens[0]);
});

test("authenticate: tokens shorter than 16 characters are refused before hashing; the first matching entry wins", async () => {
  const short = "short-token";
  assert.equal(await authenticate(request(`Bearer ${short}`), [{ name: "s", sha256: await sha256Hex(short), role: "read" }]), null);
  const hash = await sha256Hex(SECRET);
  const tokens: TokenEntry[] = [
    { name: "first", sha256: hash, role: "read" },
    { name: "second", sha256: hash, role: "write", collector: "mac" },
  ];
  assert.equal((await authenticate(request(`Bearer ${SECRET}`), tokens))?.name, "first");
});
