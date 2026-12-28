import { globSync, readFileSync } from "node:fs";
import ts from "typescript";

for (const file of globSync("src/**/*.ts")) {
  if (file.endsWith(".test.ts") || file === "src/ui/attribution/sources.ts") continue;
  const source = ts.createSourceFile(file, readFileSync(file, "utf8"), ts.ScriptTarget.Latest, true);
  const lifecycles = new Map();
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
    if ((ts.isVariableDeclaration(node) || ts.isPropertyDeclaration(node) || ts.isPropertySignature(node))
      && ts.isIdentifier(node.name) && /^(?:is)?(?:loading|loaded|pending|requested|failed|submitting|success|disposed|ready|error|processed|processing)$/i.test(node.name.text)
      && (node.type?.kind === ts.SyntaxKind.BooleanKeyword
        || node.initializer?.kind === ts.SyntaxKind.TrueKeyword || node.initializer?.kind === ts.SyntaxKind.FalseKeyword)) {
      let scope = node.parent;
      while (!ts.isFunctionLike(scope) && !ts.isSourceFile(scope) && !ts.isClassLike(scope)
        && !ts.isInterfaceDeclaration(scope) && !ts.isTypeLiteralNode(scope)) scope = scope.parent;
      const names = lifecycles.get(scope) ?? [];
      names.push(node.name.text);
      lifecycles.set(scope, names);
      if (names.length === 3) issue = "model lifecycle explicitly: " + names.join(", ");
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
