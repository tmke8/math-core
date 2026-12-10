import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import init, {
  initSync,
  InteractiveDocument,
  LatexError,
} from "../dist/math_core.js";
import * as mathCore from "../dist/math_core.js";

const wasmBytes = readFileSync(
  new URL("../dist/math_core_bg.wasm", import.meta.url),
);

// This is how a bundled application (like an Obsidian plugin) loads the module: the bytes of
// the WASM file are inlined into the bundle and passed to `initSync`.
initSync({ module: wasmBytes });

const REFERENCE = { latex: "\\eqref{eq:a}", displayStyle: false };
const LABELLED = {
  latex: "\\begin{equation}a\\label{eq:a}\\end{equation}",
  displayStyle: true,
};

describe("initialization", () => {
  it("can be repeated asynchronously", async () => {
    await init({ module_or_path: wasmBytes });
    const doc = new InteractiveDocument({});
    doc.insert(0, "x", false);
    assert.equal(doc.get(0), "<math><mi>x</mi></math>");
  });
});

describe("exports", () => {
  it("do not include `LatexToMathML`", () => {
    assert.equal("LatexToMathML" in mathCore, false);
  });
});

describe("InteractiveDocument", () => {
  it("resolves forward references", () => {
    const doc = new InteractiveDocument({});
    assert.deepEqual([...doc.splice(0, 0, [REFERENCE, LABELLED])], [0, 1]);
    assert.equal(doc.length, 2);
    assert.equal(
      doc.get(0),
      '<math><mtext><a href="#eq:a">(1)</a></mtext></math>',
    );
  });

  it("reports the snippets whose output changes", () => {
    const doc = new InteractiveDocument({});
    doc.splice(0, 0, [REFERENCE, { latex: "x", displayStyle: false }, LABELLED]);

    // An equation in front of the labelled one changes its number, and so the reference.
    const changed = doc.insert(
      1,
      "\\begin{equation}b\\end{equation}",
      true,
    );
    assert.deepEqual([...changed], [0, 1, 3]);
    assert.equal(
      doc.get(0),
      '<math><mtext><a href="#eq:a">(2)</a></mtext></math>',
    );

    // A snippet without a number, a label or a definition affects nothing else.
    assert.deepEqual([...doc.replace(2, "y", false)], [2]);

    assert.deepEqual([...doc.remove(1)], [0, 2]);
    assert.equal(doc.length, 3);

    doc.clear();
    assert.equal(doc.length, 0);
  });

  it("throws for a snippet which could not be converted", () => {
    const doc = new InteractiveDocument({});
    doc.insert(0, "x", false);
    doc.insert(1, "\\frac", false);
    assert.throws(
      () => doc.get(1),
      (e) =>
        e instanceof LatexError &&
        e.message === "Expected argument but reached end of input." &&
        e.index === 1,
    );
  });

  it("throws for an invalid macro, with the index of the macro", () => {
    const macros = new Map([
      ["RR", "\\mathbb{R}"],
      ["CC", "\\mathb{C}"],
    ]);
    assert.throws(
      () => new InteractiveDocument({ macros }),
      (e) =>
        e instanceof LatexError &&
        e.message === 'Unknown command "\\mathb".' &&
        e.context === "\\mathb{C}" &&
        e.index === 1,
    );
  });

  it("returns an error snippet with `throwOnError: false`", () => {
    const doc = new InteractiveDocument({ throwOnError: false });
    doc.insert(0, "\\frac", false);
    assert.match(doc.get(0), /^<span class="math-core-error"/);
  });

  it("throws a RangeError for an index out of range", () => {
    const doc = new InteractiveDocument({});
    assert.throws(() => doc.get(0), RangeError);
    assert.throws(() => doc.replace(0, "x", false), RangeError);
    assert.throws(() => doc.remove(0), RangeError);
  });
});
