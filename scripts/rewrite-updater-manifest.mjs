#!/usr/bin/env node
// Rewrites the Tauri updater manifest (latest.json) so its download URLs point
// at the self-hosted Nginx static mirror (e.g. https://zdai.xyz/client) instead
// of GitHub Releases or a previous mirror domain. Minisign signatures cover
// file contents, not URLs, so they stay valid unchanged — the updater still
// verifies every downloaded artifact against the pubkey baked into the app.
//
// Usage: node scripts/rewrite-updater-manifest.mjs <latest-json> <tag> <base-url> [output]

import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

const [input, rawTag, rawBaseUrl, output = "latest-nginx.json"] =
  process.argv.slice(2);

if (!input || !rawTag || !rawBaseUrl) {
  console.error(
    "Usage: node scripts/rewrite-updater-manifest.mjs <latest-json> <tag> <base-url> [output]",
  );
  process.exit(1);
}

const tag = rawTag.trim();
if (
  !/^v?[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/.test(
    tag,
  )
) {
  console.error(`Invalid release tag: ${rawTag}`);
  process.exit(1);
}

const normalizedBase = rawBaseUrl.trim().replace(/\/+$/, "");
let parsedBaseUrl;
try {
  parsedBaseUrl = new URL(normalizedBase);
} catch {
  console.error(`Invalid baseUrl: ${rawBaseUrl}`);
  process.exit(1);
}

const baseAfterScheme = normalizedBase.slice("https://".length);
let decodedBasePath = "";
try {
  decodedBasePath = decodeURIComponent(parsedBaseUrl.pathname);
} catch {
  console.error(`Invalid URL-encoded path in baseUrl: ${rawBaseUrl}`);
  process.exit(1);
}

if (
  !normalizedBase.startsWith("https://") ||
  parsedBaseUrl.protocol !== "https:" ||
  !parsedBaseUrl.hostname ||
  parsedBaseUrl.username ||
  parsedBaseUrl.password ||
  parsedBaseUrl.search ||
  parsedBaseUrl.hash ||
  normalizedBase.includes("..") ||
  decodedBasePath.includes("..") ||
  baseAfterScheme.includes("//")
) {
  console.error(
    `Invalid baseUrl: ${rawBaseUrl} (must be https://<host>[/<path>] without "..", "//", credentials, query, or hash)`,
  );
  process.exit(1);
}

const targetBase = parsedBaseUrl.pathname.endsWith(`/${tag}`)
  ? normalizedBase
  : `${normalizedBase}/${tag}`;

const rawManifest = readFileSync(input, "utf8").replace(/^\uFEFF/, "");
const manifest = JSON.parse(rawManifest);

const expectedVersion = tag.replace(/^v/, "");
if (
  typeof manifest?.version !== "string" ||
  manifest.version.trim() !== expectedVersion
) {
  console.error(
    `Manifest version mismatch in ${input}: expected "${expectedVersion}" (from tag "${tag}"), got ${JSON.stringify(manifest?.version)}`,
  );
  process.exit(1);
}

const platforms = Object.entries(manifest.platforms ?? {});
if (platforms.length === 0) {
  console.error(`No platforms found in ${input}`);
  process.exit(1);
}

// Mirrored artifacts live at <base>/<tag>/<file>; on GitHub Releases they live
// at .../releases/download/<tag>/<file>. Rebuild from the basename rather than
// prefix-replacing so an unexpected layout fails loudly here.
const expectedMirrorTagSegment = `/v${expectedVersion}`;

for (const [key, entry] of platforms) {
  if (
    typeof entry?.url !== "string" ||
    entry.url.trim() === "" ||
    typeof entry?.signature !== "string" ||
    entry.signature.trim() === ""
  ) {
    console.error(`Platform ${key} is missing non-empty url or signature`);
    process.exit(1);
  }

  let parsedEntryUrl;
  try {
    parsedEntryUrl = new URL(entry.url.trim());
  } catch {
    console.error(`Platform ${key} has invalid url: ${entry.url}`);
    process.exit(1);
  }

  if (parsedEntryUrl.protocol !== "https:" || !parsedEntryUrl.hostname) {
    console.error(`Platform ${key} url must use https://: ${entry.url}`);
    process.exit(1);
  }

  if (parsedEntryUrl.pathname.endsWith("/")) {
    console.error(`Platform ${key} url is missing filename: ${entry.url}`);
    process.exit(1);
  }

  const dir = path.posix.dirname(parsedEntryUrl.pathname);
  const name = path.posix.basename(parsedEntryUrl.pathname);
  if (!name || name === "." || name === ".." || name === "/") {
    console.error(`Platform ${key} url has invalid filename: ${entry.url}`);
    process.exit(1);
  }

  const isGitHubRelease =
    parsedEntryUrl.hostname === "github.com" &&
    dir.endsWith(`/releases/download/${tag}`);
  const isExistingMirror =
    parsedEntryUrl.hostname !== "github.com" &&
    (dir.endsWith(`/${tag}`) || dir.endsWith(expectedMirrorTagSegment));

  if (!isGitHubRelease && !isExistingMirror) {
    console.error(
      `Platform ${key} has unexpected url for ${tag}: ${entry.url}`,
    );
    process.exit(1);
  }

  entry.url = `${targetBase}/${name}`;
}

writeFileSync(output, `${JSON.stringify(manifest, null, 2)}\n`, "utf8");
console.log(
  `Wrote ${output} with ${platforms.length} platforms pointing at ${targetBase}/`,
);
