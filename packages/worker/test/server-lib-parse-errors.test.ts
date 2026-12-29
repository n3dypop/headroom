// Malformed-JSON refusals of server-lib.ts: applied migrations and token lists.
import assert from "node:assert/strict";
import test from "node:test";
import { appliedMigrations, readTokenList, Refusal } from "../scripts/server-lib.ts";

test("appliedMigrations refuses output that is not JSON", () => {
  assert.throws(() => appliedMigrations("not json {"), (e: unknown) => e instanceof Refusal && e.message === "Couldn't read the applied migrations");
});

test("appliedMigrations still reads valid output", () => {
  assert.deepEqual(appliedMigrations(JSON.stringify([{ results: [{ name: "0001.sql" }] }])), ["0001.sql"]);
});

test("readTokenList refuses text that is not JSON, naming what it was", () => {
  assert.throws(() => readTokenList("[oops"), (e: unknown) => e instanceof Refusal && e.message === "The token list isn't a JSON array");
  assert.throws(() => readTokenList("nope", "Import file"), (e: unknown) => e instanceof Refusal && e.message === "Import file isn't a JSON array");
});

test("readTokenList accepts an empty array", () => {
  assert.deepEqual(readTokenList("[]"), []);
});
