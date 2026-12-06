// Browser stand-in for the two `bun:test` exports the pinned vectors.test.ts uses (`test`,
// `expect(..).toBe(..)`), so that file runs UNMODIFIED in a page. Semantics: toBe is Object.is
// (Bun's toBe); a test fails on its first failed expectation or any thrown error.
type Case = { name: string; fn: () => unknown };
export const cases: Case[] = [];
export let expects = 0;
export function test(name: string, fn: () => unknown): void {
  cases.push({ name, fn });
}
export function expect(actual: unknown) {
  return {
    toBe(expected: unknown) {
      expects++;
      if (!Object.is(actual, expected)) throw new Error(`expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
    },
  };
}
