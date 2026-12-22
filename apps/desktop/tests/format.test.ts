import assert from "node:assert/strict";
import { test } from "node:test";
import { auto, display, parseNumber } from "../src/lib/format.ts";

test("numbers follow the same rules as the reports", () => {
  assert.equal(auto(1234567), "1.234.567");
  assert.equal(auto(0.05), "0,0500");
  assert.equal(display(0.0004, "p_value"), "< 0,001");
  assert.equal(display(null), "—");
});

test("decimal comma and point are both accepted", () => {
  assert.equal(parseNumber("1.234,5"), 1234.5);
  assert.equal(parseNumber("0.25"), 0.25);
  assert.equal(parseNumber("abc"), null);
});
