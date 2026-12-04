import { describe, it } from "node:test";
import { RuleTester } from "eslint";
import rule from "./no-html-injection.mjs";

RuleTester.describe = describe;
RuleTester.it = it;

new RuleTester({ languageOptions: { ecmaVersion: 2022, sourceType: "module" } }).run(
  "no-html-injection",
  rule,
  {
    valid: [
      "el.textContent = 'x';",
      "const html = el.innerHTML;",
      "el.append(node);",
      "writer.write('x');"
    ],
    invalid: [
      { code: "el.innerHTML = s;", errors: [{ messageId: "assign" }] },
      { code: "el['outerHTML'] = s;", errors: [{ messageId: "assign" }] },
      { code: "el.innerHTML += s;", errors: [{ messageId: "assign" }] },
      { code: "el.insertAdjacentHTML('beforeend', s);", errors: [{ messageId: "call" }] },
      { code: "document.write(s);", errors: [{ messageId: "write" }] }
    ]
  }
);
