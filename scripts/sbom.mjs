#!/usr/bin/env node
// Generate a CycloneDX 1.5 SBOM from Cargo metadata.
//
// Cargo already knows every package and version in the lockfile. This script
// uses that data without adding another Rust tool to the release path. The
// output is deterministic for a given metadata document: components are sorted
// by package URL.
//
// Usage: node scripts/sbom.mjs [output.json]

import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";

const output = process.argv[2] || "target/sbom.cdx.json";
const metadata = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version", "1"], {
    encoding: "utf8",
    maxBuffer: 128 * 1024 * 1024,
  }),
);

const components = metadata.packages
  .map((pkg) => {
    const purl = `pkg:cargo/${encodeURIComponent(pkg.name)}@${encodeURIComponent(pkg.version)}`;
    const component = {
      type: "library",
      "bom-ref": purl,
      name: pkg.name,
      version: pkg.version,
      purl,
    };
    if (pkg.license) {
      component.licenses = [{ expression: pkg.license }];
    }
    return component;
  })
  .sort((a, b) => a.purl.localeCompare(b.purl));

const root = metadata.packages.find((pkg) => metadata.workspace_members.includes(pkg.id));
const bom = {
  bomFormat: "CycloneDX",
  specVersion: "1.5",
  version: 1,
  metadata: {
    tools: [{ name: "iron scripts/sbom.mjs", version: "1" }],
    component: {
      type: "application",
      name: "iron",
      version: root?.version || "0.0.0",
    },
  },
  components,
};

writeFileSync(output, `${JSON.stringify(bom, null, 2)}\n`);
console.log(`wrote ${output} with ${components.length} components`);
