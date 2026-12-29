import regexp from "eslint-plugin-regexp";
import js from "@eslint/js";
import globals from "globals";
import tseslint from "typescript-eslint";
import noHtmlInjection from "./eslint-rules/no-html-injection.mjs";

const aetrain = { rules: { "no-html-injection": noHtmlInjection } };

export default tseslint.config(
  {
    ignores: ["dist/**", "output/playwright/**", "node_modules/**", "playwright-report/**", "test-results/**", "src/ui/attribution/sources.ts"]
  },
  js.configs.recommended,
  {
    files: ["src/journey/**/*.ts"],
    plugins: { regexp },
    rules: {
      "regexp/no-super-linear-backtracking": "error",
      "regexp/no-super-linear-move": "error",
      "regexp/no-useless-escape": "error"
    }
  },
  {
    files: ["src/data/**/*.ts"],
    ignores: ["src/**/*.test.ts"],
    rules: { "no-await-in-loop": "error" }
  },
  ...tseslint.configs.recommended,
  {
    plugins: { "@aetrain": aetrain },
    languageOptions: { globals: { ...globals.browser, ...globals.node } },
    linterOptions: { reportUnusedDisableDirectives: "off" },
    rules: {
      "@aetrain/no-html-injection": "error",
      "no-restricted-imports": ["error", {
        paths: ["lodash", "moment", "axios", "uuid", "rimraf", "glob"]
      }],
      "@typescript-eslint/no-unused-vars": ["error", { argsIgnorePattern: "^_", varsIgnorePattern: "^_" }]
    }
  },
  {
    files: ["src/**/*.ts"],
    ignores: ["src/config/**", "src/**/*.test.ts"],
    rules: {
      "@typescript-eslint/no-non-null-assertion": "error",
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/ban-ts-comment": "error",
      "no-restricted-syntax": ["error",
        {
          selector: "MemberExpression[object.name='process'][property.name='env'], MemberExpression[object.type='MetaProperty'][property.name='env']",
          message: "Read browser configuration through src/config."
        }
      ]
    }
  },
  {
    files: ["src/**/*.ts"],
    ignores: ["src/**/*.test.ts"],
    languageOptions: { parserOptions: { project: "./tsconfig.json", tsconfigRootDir: import.meta.dirname } },
    rules: {
      "@typescript-eslint/no-unnecessary-condition": "error",
      "@typescript-eslint/switch-exhaustiveness-check": "error",
      "no-empty": "error",
      "preserve-caught-error": "error",
      "@typescript-eslint/no-floating-promises": "error",
      "@typescript-eslint/no-misused-promises": "error"
    }
  },
  {
    // Allowlist for the HTML-injection rule.
    //  - html.ts: the `html` runtime parses its own *static* template literals
    //    into a <template>; interpolated values are bound via DOM APIs.
    //  - surface-tooltip.ts: the map tooltip still swaps escaped markup in via
    //    innerHTML (one sink, setTooltipHtml). Every dynamic value is run
    //    through escapeHtml() in surface-tooltip-html.ts, and presentation is
    //    CSS classes only (no style="" attributes), so it is also CSP-clean.
    files: ["src/ui/runtime/html.ts", "src/map/surface-tooltip.ts"],
    rules: { "@aetrain/no-html-injection": "off" }
  },
  {
    files: ["eslint-rules/**", "scripts/**", "*.config.js"],
    rules: { "@typescript-eslint/no-require-imports": "off" }
  }
);
