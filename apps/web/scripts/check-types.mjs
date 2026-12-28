import { globSync, readFileSync } from "node:fs";
import ts from "typescript";

for (const file of globSync("src/**/*.ts")) {
  if (file.endsWith(".test.ts") || file === "src/ui/attribution/sources.ts") continue;
  const source = ts.createSourceFile(file, readFileSync(file, "utf8"), ts.ScriptTarget.Latest, true);
  function visit(node) {
    let issue;
    if (ts.isNonNullExpression(node)) issue = "non-null assertion";
    if (node.kind === ts.SyntaxKind.AnyKeyword) issue = "explicit any";
    if (ts.isAsExpression(node) && ts.isAsExpression(node.expression)
      && node.expression.type.kind === ts.SyntaxKind.UnknownKeyword) issue = "double cast";
    if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)
      && node.expression.name.text === "parse" && node.expression.expression.getText(source) === "JSON"
      && file !== "src/lib/parse-json.ts") issue = "untyped JSON parsing";
    if (ts.isBinaryExpression(node)
      && [ts.SyntaxKind.BarBarToken, ts.SyntaxKind.QuestionQuestionToken].includes(node.operatorToken.kind)
      && ts.isObjectLiteralExpression(node.right) && !node.right.properties.length
      && /^(?:routeData|message[.]dataset[.]routeData|state[.]distFromLast)$/.test(node.left.getText(source))) {
      issue = "validated route maps must not silently default to an empty graph";
    }
    if (issue) {
      const { line, character } = source.getLineAndCharacterOfPosition(node.getStart());
      console.error(`${file}:${line + 1}:${character + 1} ${issue}`);
      process.exitCode = 1;
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
}
