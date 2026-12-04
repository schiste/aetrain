// @aetrain/no-html-injection
//
// Flags the DOM sinks that turn strings into live markup:
//   - assignments to `innerHTML` / `outerHTML`
//   - `insertAdjacentHTML(...)`, `setHTMLUnsafe(...)`
//   - `document.write(...)` / `document.writeln(...)`
//
// UI code must build DOM through the `html` tagged template (src/ui/runtime/
// html.ts) or DOM APIs. Files that legitimately need a sink are allowlisted in
// eslint.config.js, not with scattered inline disables.

const ASSIGN_PROPS = new Set(["innerHTML", "outerHTML"]);
const CALL_PROPS = new Set(["insertAdjacentHTML", "setHTMLUnsafe"]);

function propertyName(member) {
  if (!member || member.type !== "MemberExpression") return null;
  if (!member.computed && member.property.type === "Identifier") return member.property.name;
  if (member.computed && member.property.type === "Literal" && typeof member.property.value === "string") {
    return member.property.value;
  }
  return null;
}

/** @type {import("eslint").Rule.RuleModule} */
export default {
  meta: {
    type: "problem",
    docs: { description: "Disallow assigning markup strings to the DOM (XSS sinks)." },
    schema: [],
    messages: {
      assign: "Assigning to `{{name}}` is an HTML injection sink. Use the `html` template helper or DOM APIs.",
      call: "`{{name}}()` is an HTML injection sink. Use the `html` template helper or DOM APIs.",
      write: "`document.{{name}}()` is an HTML injection sink."
    }
  },
  create(context) {
    return {
      AssignmentExpression(node) {
        const name = propertyName(node.left);
        if (name && ASSIGN_PROPS.has(name)) {
          context.report({ node, messageId: "assign", data: { name } });
        }
      },
      CallExpression(node) {
        const callee = node.callee;
        const name = propertyName(callee);
        if (!name) return;
        if (CALL_PROPS.has(name)) {
          context.report({ node, messageId: "call", data: { name } });
        } else if (
          (name === "write" || name === "writeln") &&
          callee.object.type === "Identifier" &&
          callee.object.name === "document"
        ) {
          context.report({ node, messageId: "write", data: { name } });
        }
      }
    };
  }
};
