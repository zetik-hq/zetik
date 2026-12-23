import { createHash } from "node:crypto";

/**
 * SHA-256 digests of lower-cased third-party labeling product and vendor names.
 * Digests let the tests reject those names without writing them in the repository.
 */
const BRAND_DIGESTS: ReadonlySet<string> = new Set([
  "a177ad7421ac2ee62493cce21847776f85aabf1da0a1d02c7a623bda135666e9",
  "2e4073afd97352f5eaa7be7bc608f154cc11acd8d6bc001ce3ee604874c0d015",
  "947557de76cbe94c81bad83b7c65e713ae499f9ef9a48c029bc1fe30d725dc2b",
  "550c9cd696cf6b03038d9d88b8e29ed10a990067ba4140ef3f7d6dda7e1188d9",
  "ca5266119e5a18b3dd7d00bae7fb5392f72ef48fbb50aa4dcae890528f261852",
  "848bf54cd552d26c1e5d0b22fe48b00da1e474de4b9ab9f8282fa7fc5f9045b2",
  "8c84eb874bac317b2cb87d2bab14658b3db563bafaa376f89af146c91fb89674",
  "510bcb74ab0a8b40c6a4458e28a6fbe7ccc95a640769d24a86efa2c9bfb63191",
  "6637e9a7b2324f2451a9e60b7e05dd50f5d6afd944f038f2d41cd3a8f80700fa",
  "95f702998b36f26dd73acf0ebf2118713e01b0863000161a9dc8f441b468a299",
  "5df03be2676acc2616244595815da0ff5ef56746272f11c2dddd2c193b9f1dd7",
]);

function digest(token: string): string {
  return createHash("sha256").update(token).digest("hex");
}

/** Returns every word of `text` whose lower-cased form is a listed brand name. */
export function findBrandNames(
  text: string,
  digests: ReadonlySet<string> = BRAND_DIGESTS,
): string[] {
  const words = new Set(text.toLowerCase().match(/[a-z]+/g) ?? []);
  return [...words].filter((word) => digests.has(digest(word)));
}

/** Digest set for a made-up name, to prove the guard detects what it lists. */
export function digestsFor(...names: string[]): ReadonlySet<string> {
  return new Set(names.map((name) => digest(name.toLowerCase())));
}
