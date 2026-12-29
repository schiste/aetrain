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
    if (ts.isAsExpression(node) && file.startsWith("src/data/") && file.endsWith("-artifacts.ts")
      && /\bRaw[A-Z]/.test(node.type.getText(source))) issue = "parse artifact rows before returning or emitting them";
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
    if (ts.isCatchClause(node) && node.block.statements.length === 0) issue = "empty catch";
    if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)
      && node.expression.name.text === "catch") {
      const handler = node.arguments[0];
      if (handler && (ts.isArrowFunction(handler) || ts.isFunctionExpression(handler))) {
        const body = handler.body;
        if ((ts.isBlock(body) && !body.statements.length) || body.kind === ts.SyntaxKind.NullKeyword
          || (ts.isIdentifier(body) && body.text === "undefined")
          || (ts.isArrayLiteralExpression(body) && !body.elements.length)
          || (ts.isElementAccessExpression(body) && !handler.parameters.length)) issue = "silent promise fallback";
      }
    }
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken
      && ts.isIdentifier(node.left) && node.left.text === "emitChain" && ts.isExpressionStatement(node.parent)
      && ts.isBlock(node.parent.parent)) {
      const statements = node.parent.parent.statements;
      const next = statements[statements.indexOf(node.parent) + 1];
      if (!next || !ts.isExpressionStatement(next) || !ts.isAwaitExpression(next.expression)
        || next.expression.expression.getText(source) !== node.left.text) {
        issue = "observe the queued chunk immediately, before another download can stall";
      }
    }
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)
      && node.expression.text === "mutateTrip" && node.arguments.length < 2) {
      issue = "async trip edits need an operation key before mutation";
    }
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken
      && ts.isPropertyAccessExpression(node.left) && node.left.name.text === "onmessage"
      && file === "src/journey/travel.ts" && !/p\.worker\s*!==\s*worker/.test(node.right.getText(source))) {
      issue = "reject late timetable replies from a replaced worker";
    }
    if (!file.startsWith("src/lib/formatters/")
      && ((ts.isIdentifier(node) && node.text === "Intl")
        || (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)
          && /^toLocale(?:Date|Time)?String$/.test(node.expression.name.text)))) {
      issue = "keep locale policy in lib/formatters";
    }
    if (ts.isCallExpression(node)) {
      const call = node.expression;
      const name = ts.isPropertyAccessExpression(call) ? call.name.text : ts.isIdentifier(call) ? call.text : "";
      if (name === "fetch" && file.startsWith("src/ui/components/")) issue = "load data outside leaf components";
      if (file.startsWith("src/journey/")) {
        if (name.endsWith("Sync")) issue = "avoid synchronous I/O in journey code";
        if (ts.isPropertyAccessExpression(call)) {
          const object = call.expression.getText(source);
          if (name === "filter" && object === "fares") issue = "index fare lookups per shard";
          if (name === "includes" && object === "trip") {
            for (let parent = node.parent; parent && !ts.isFunctionDeclaration(parent); parent = parent.parent) {
              if (ts.isCallExpression(parent) && ts.isPropertyAccessExpression(parent.expression)
                && parent.expression.name.text === "filter") issue = "index trip membership outside the filter";
            }
          }
        }
      }
      if (name === "pipe") issue = "use a pipeline with error handling";
      if (name === "createObjectURL" && !source.text.includes(".revokeObjectURL(")) issue = "missing Blob URL release";
      if (file.startsWith("src/ui/shell/")) {
        if (["setTimeout", "setInterval", "requestAnimationFrame"].includes(name)
          && file !== "src/ui/shell/feedback.ts") issue = "use connection-owned feedback timers";
        if (name === "addEventListener" && !/\b(?:signal|once:\s*true)\b/.test(node.arguments[2]?.getText(source) ?? "")
          && !source.text.includes(".removeEventListener(")) issue = "unowned shell listener";
      }
    }
    if (ts.isNewExpression(node) && /^(?:Mutation|Intersection|Resize)Observer$/.test(node.expression.getText(source))
      && !source.text.includes(".disconnect(")
      && !(file === "src/map/surface-input.ts" && source.text.includes("ctx.resizeObserver = observer;")
        && readFileSync("src/map/surface-lifecycle.ts", "utf8").includes("ctx.resizeObserver?.disconnect()"))) issue = "missing observer disconnect";
    if (file.startsWith("src/data/") && ts.isAwaitExpression(node)) {
      for (let parent = node.parent; parent && !ts.isFunctionLike(parent); parent = parent.parent) {
        if (!ts.isIterationStatement(parent, false)) continue;
        const mirror = file === "src/data/artifact-transport.ts" && ts.isForOfStatement(parent)
          && parent.expression.getText(source) === "basePaths"
          && source.text.slice(parent.getStart(), node.getStart()).includes("no-await-in-loop");
        if (!mirror) issue = "overlap independent data requests";
        break;
      }
    }
    if (ts.isNewExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === "Map"
      && ts.isVariableDeclaration(node.parent) && !ts.findAncestor(node, ts.isFunctionLike)
      && (file !== "src/ui/runtime/coverage.ts" || node.parent.name.getText(source) !== "COUNTRY_ALIASES")) {
      issue = "bound mutable caches or scope them to a query";
    }
    if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)
      && node.expression.name.text === "setItem" && /(?:^|\.)localStorage$/.test(node.expression.expression.getText(source))) {
      const preference = file === "src/ui/components/ae-debug-toggles.ts"
        && ts.findAncestor(node, ts.isFunctionLike)?.name?.getText(source) === "storePreference";
      if (!preference && file !== "src/journey/storage.ts") issue = "write localStorage through its versioned adapter";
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
