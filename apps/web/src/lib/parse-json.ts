// JSON.parse returns any. Require the caller to narrow the result before use.
export function parseJson(text: string): unknown {
  return JSON.parse(text);
}
