import assert from "node:assert/strict";
import test from "node:test";
import { validatePublicEnv } from "./public-env.ts";

test("Vite accepts same-origin dataset paths and public HTTP(S) buckets", () => {
  for (const root of ["/", "/data/fixture/", "https://example.org/", "http://localhost:2403/data/"]) {
    validatePublicEnv({ VITE_DATA_BASE_URL: root, PROD: false });
  }
});

test("reject unexpected public keys and credentials without repeating their values", () => {
  for (const root of [undefined, "", "//host", "file:///data", "https://", "https://user:private@host/", "/?private", "/#private"]) {
    assert.throws(() => validatePublicEnv({ VITE_DATA_BASE_URL: root }),
      error => error instanceof Error && !error.message.includes("private"));
  }
  assert.throws(() => validatePublicEnv({ VITE_DATA_BASE_URL: "/", VITE_OTHER: "private" }), /Unapproved/);
});
