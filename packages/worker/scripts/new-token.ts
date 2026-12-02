// Creates a per-device credential. The token is stored only on the device; only a hash entry is added to the Worker secret TOKENS.
// scripts/server.ts (tokens add) does the same and stores the list too; this prints the line only, for a list kept by hand.
//
//   node packages/worker/scripts/new-token.ts read iphone
//   node packages/worker/scripts/new-token.ts write mac        # use the PC name (collector_id) as the name
//
// The token is shown only once. Store it in Scriptable's Keychain on the iPhone, and in the OS credential store on a PC.
import { COLLECTOR_NAME } from "../src/auth.ts";
import { newToken } from "./server-lib.ts";

const [role, name] = process.argv.slice(2);
if ((role !== "read" && role !== "write") || !name || !COLLECTOR_NAME.test(name)) {
  console.error("Usage: node packages/worker/scripts/new-token.ts <read|write> <name (lowercase letters, digits, -)>");
  process.exit(2);
}

const { token, entry } = await newToken(role, name);

console.log(`Token (store it on ${name}; it can't be shown again):\n  ${token}\n`);
console.log("Line to add to the TOKENS array:");
console.log(`  ${JSON.stringify(entry)}`);
