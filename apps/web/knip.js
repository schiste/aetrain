export default {
  "entry": [
    "*.config.ts", "e2e/*.spec.ts", "src/main.ts", "src/ui/tokens.css", "src/**/*.test.ts",
    "scripts/*.{mjs,test.ts}", "eslint.config.js", "eslint-rules/*.test.mjs", "public/aetrain-sw.js"
  ],
  "project": ["src/**/*.{ts,css}", "e2e/**/*.ts", "scripts/*.{mjs,ts}", "eslint-rules/*.mjs", "*.config.{ts,js}"],
  "eslint": false,
  "playwright": false,
  "vite": false,
  // Track font packages referenced only through stylesheet imports.
  compilers: {
    css: source => Array.from(source.matchAll(/@import\s+("[^"]+"|'[^']+')/g),
      ([, path]) => `import ${path};`).join("\n")
  }
};
