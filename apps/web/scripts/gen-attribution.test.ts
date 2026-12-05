import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { buildAttribution, renderSourcesModule } from "./gen-attribution.mjs";

const sources = buildAttribution();

test("every entry has the full DataSource shape", () => {
  assert.ok(sources.length > 0);
  for (const source of sources) {
    assert.match(source.id, /^[a-z0-9-]+$/);
    assert.ok(source.provider.length > 0);
    assert.ok(source.licence.length > 0);
    assert.ok(source.spdx === null || /^[A-Za-z0-9.+-]+$/.test(source.spdx));
    assert.match(source.licenceUrl, /^https:\/\//);
    assert.match(source.sourceUrl, /^https:\/\//);
  }
});

test("entries are de-duplicated by provider", () => {
  const providers = sources.map((s) => s.provider);
  assert.equal(new Set(providers).size, providers.length);
  assert.equal(new Set(sources.map((s) => s.id)).size, sources.length);
  assert.equal(sources.filter((s) => /Geofabrik/.test(s.provider)).length, 1);
});

test("core open-data providers are present with their licences", () => {
  const find = (re: RegExp) => sources.find((s) => re.test(s.provider));
  assert.equal(find(/OpenStreetMap/)?.spdx, "ODbL-1.0");
  assert.equal(find(/^Wikidata$/)?.spdx, "CC0-1.0");
  assert.equal(find(/^SNCF$/)?.spdx, "ODbL-1.0");
});

test("checked-in sources.ts is up to date with the manifests", () => {
  const onDisk = readFileSync(new URL("../src/ui/attribution/sources.ts", import.meta.url), "utf8");
  assert.equal(onDisk, renderSourcesModule(sources), "run `npm run gen:attribution`");
});

test("sources without a curated rule fall back to their manifest provider, and fail without one", () => {
  const dir = mkdtempSync(join(tmpdir(), "aetrain-attribution-"));
  try {
    for (const file of ["registry.europe.toml", "stage1.sources.toml", "geometry-authorities.toml"]) {
      writeFileSync(join(dir, file), "");
    }
    const manifest = (extra: string) =>
      writeFileSync(
        join(dir, "europe.gtfs.sources.toml"),
        `[[source]]\nid = "xx-example-gtfs"\nurl = "https://example.org/gtfs.zip"\nactive = true\n${extra}` +
          `\n[[source]]\nid = "yy-inactive-gtfs"\nurl = "https://example.org/off.zip"\nactive = false\n`
      );

    manifest(`provider = "Example Rail"\nlicence = "CC BY 4.0"\n`);
    const built = buildAttribution(dir);
    assert.deepEqual(built.map((s) => s.provider), ["Example Rail"], "inactive sources are not credited");
    assert.equal(built[0]?.licence, "CC BY 4.0");

    manifest("");
    assert.throws(() => buildAttribution(dir), /no provider for manifest source "xx-example-gtfs"/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
