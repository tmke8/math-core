import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { LatexError, LatexToMathML } from "../dist/math_core.js";

/**
 * @param {string} actual
 * @param {string} expected
 */
function assertIncludes(actual, expected) {
  assert.ok(
    actual.includes(expected),
    `expected ${JSON.stringify(actual)} to include ${JSON.stringify(expected)}`,
  );
}

/**
 * @param {string} actual
 * @param {string} expected
 */
function assertNotIncludes(actual, expected) {
  assert.ok(
    !actual.includes(expected),
    `expected ${JSON.stringify(actual)} not to include ${JSON.stringify(expected)}`,
  );
}

describe("Convert Tests", function () {
  describe("Simple commands", function () {
    const converter = new LatexToMathML({});
    it("should convert simple command correctly", function () {
      const latex = "x\\sum x";
      const displayStyle = false;
      assert.equal(
        converter.convert_with_local_state(latex, displayStyle),
        "<math><mi>x</mi><mo>∑</mo><mi>x</mi></math>",
      );
    });
    it("should convert simple command correctly in display style", function () {
      const latex = "x\\sum x";
      const displayStyle = true;
      assert.equal(
        converter.convert_with_local_state(latex, displayStyle),
        '<math display="block"><mi>x</mi><mo>∑</mo><mi>x</mi></math>',
      );
    });
  });
  describe("Nesting depth", function () {
    const latex = "{".repeat(40) + "x" + "}".repeat(40);
    it("should limit the nesting depth by default", function () {
      const converter = new LatexToMathML({});
      assert.throws(
        () => converter.convert_with_local_state(latex, false),
        LatexError,
      );
    });
    it("should allow raising the limit", function () {
      const converter = new LatexToMathML({ maxDepth: 100 });
      assertIncludes(
        converter.convert_with_local_state(latex, false),
        "<mi>x</mi>",
      );
    });
  });
  describe("Local equation numbering", function () {
    it("should convert equation with local numbering", function () {
      const converter = new LatexToMathML({
        prettyPrint: "auto",
      });
      const latex = "\\begin{align}x\\\\y\\end{align}";
      const displayStyle = true;
      const output = converter.convert_with_local_state(latex, displayStyle);
      assertIncludes(output, "(1)");
      assertIncludes(output, "(2)");
      const output2 = converter.convert_with_local_state(latex, displayStyle);
      assertIncludes(output2, "(1)");
      assertIncludes(output2, "(2)");
    });
  });
  describe("Tagging strategy", function () {
    const equation = "\\begin{equation}x\\end{equation}";
    it("should number as AMSmath does by default", function () {
      const converter = new LatexToMathML({});
      assertIncludes(converter.convert_with_local_state(equation, true), "(1)");
      assert.equal(
        converter.convert_with_local_state("x", true),
        '<math display="block"><mi>x</mi></math>',
      );
    });
    it("should not number anything with 'none'", function () {
      const converter = new LatexToMathML({ tags: "none" });
      assertNotIncludes(
        converter.convert_with_local_state(equation, true),
        "<mtext>",
      );
    });
    it("should number plain block equations with 'all'", function () {
      const converter = new LatexToMathML({ tags: "all" });
      assertIncludes(converter.convert_with_local_state("x", true), "(1)");
      assert.equal(
        converter.convert_with_local_state("x", false),
        "<math><mi>x</mi></math>",
      );
    });
    it("should reject an unknown value", function () {
      // @ts-expect-error
      assert.throws(() => new LatexToMathML({ tags: "some" }));
    });
  });
  describe("Global equation numbering", function () {
    const converter = new LatexToMathML({
      prettyPrint: "auto",
    });
    it("should convert equation with global numbering", function () {
      const latex = "\\begin{align}x\\\\y\\end{align}";
      const displayStyle = true;
      const output = converter.convert_with_global_state(latex, displayStyle);
      assertIncludes(output, "(1)");
      assertIncludes(output, "(2)");
      const output2 = converter.convert_with_global_state(
        latex,
        displayStyle,
      );
      assertIncludes(output2, "(3)");
      assertIncludes(output2, "(4)");
    });
    it("should convert equation with global numbering, the second time", function () {
      converter.reset_global_state();
      const latex = "\\begin{align}x\\\\y\\end{align}";
      const displayStyle = true;
      const output = converter.convert_with_global_state(latex, displayStyle);
      assertIncludes(output, "(1)");
      assertIncludes(output, "(2)");
      const output2 = converter.convert_with_global_state(
        latex,
        displayStyle,
      );
      assertIncludes(output2, "(3)");
      assertIncludes(output2, "(4)");
    });
  });
  describe("Macros", function () {
    it("should convert with custom macros", function () {
      const macros = new Map();
      macros.set("RR", "\\mathbb{R}");
      const converter = new LatexToMathML({
        macros,
      });
      const latex = "\\RR";
      const displayStyle = false;
      assert.equal(
        converter.convert_with_local_state(latex, displayStyle),
        "<math><mi>ℝ</mi></math>",
      );
    });
    it("should throw an error on invalid macro definition", function () {
      const macros = new Map();
      macros.set("RR", "\\mathb{R}");
      assert.throws(
        () => {
          new LatexToMathML({
            macros,
          });
        },
        (e) => {
          // The error contains the correct context and location.
          assert.ok(e instanceof LatexError);
          assert.match(e.message, /Unknown command "\\mathb"./);
          assert.equal(e.label, "unknown command");
          assert.equal(e.context, "\\mathb{R}");
          assert.equal(e.start, 0);
          assert.equal(e.end, 6);
          assert.equal(e.index, 0);
          return true;
        },
      );
    });
    it("should give the index of the invalid macro definition", function () {
      const macros = new Map();
      macros.set("RR", "\\mathbb{R}");
      macros.set("CC", "\\mathb{C}");
      assert.throws(
        () => {
          new LatexToMathML({
            macros,
          });
        },
        (e) => {
          assert.ok(e instanceof LatexError);
          assert.equal(e.context, "\\mathb{C}");
          assert.equal(e.index, 1);
          return true;
        },
      );
    });
  });
  describe("Config parse errors", function () {
    it("should throw an error on invalid prettyPrint value", function () {
      assert.throws(() => {
        new LatexToMathML({
          // @ts-expect-error
          prettyPrint: "sometimes",
        });
      }, { message: /Invalid value for prettyPrint/ });
    });
    it("should throw an error on invalid macro map", function () {
      const macros = new Map();
      macros.set("RR", 42);
      assert.throws(() => {
        new LatexToMathML({
          macros,
        });
      }, { message: /Invalid macros map/ });
    });
  });
  describe("Continue on error", function () {
    it("should continue on error", function () {
      const converter = new LatexToMathML({
        throwOnError: false,
      });
      const latex = "𐌸\\asdf";
      const displayStyle = false;
      assert.equal(
        converter.convert_with_local_state(latex, displayStyle),
        '<span class="math-core-error" title="1: Unknown command &quot;\\asdf&quot;."><code>𐌸\\asdf</code></span>',
      );
    });
  });
  describe("Converting all snippets at once", function () {
    it("should resolve forward references", function () {
      const converter = new LatexToMathML({});
      const [snippet1, snippet2] = converter.convert_all([
        { latex: "\\eqref{eq:a}", displayStyle: false },
        {
          latex: "\\begin{align}x\\label{eq:a}\\end{align}",
          displayStyle: true,
        },
      ]);
      assertIncludes(snippet1, "(1)");
      assertIncludes(snippet2, "(1)");
    });
    it("should return an empty array for no snippets", function () {
      const converter = new LatexToMathML({});
      assert.deepEqual(converter.convert_all([]), []);
    });
    it("should throw an error which points at the failing snippet", function () {
      const converter = new LatexToMathML({});
      assert.throws(
        () => {
          converter.convert_all([
            { latex: "x", displayStyle: false },
            { latex: "\\asdf", displayStyle: false },
          ]);
        },
        (e) => {
          assert.ok(e instanceof LatexError);
          assert.match(e.message, /Unknown command "\\asdf"./);
          assert.equal(e.index, 1);
          assert.equal(e.start, 0);
          assert.equal(e.end, 5);
          return true;
        },
      );
    });
    it("should continue on error", function () {
      const converter = new LatexToMathML({ throwOnError: false });
      const output = converter.convert_all([
        { latex: "\\asdf", displayStyle: false },
        { latex: "x", displayStyle: false },
      ]);
      assert.equal(
        output[0],
        '<span class="math-core-error" title="0: Unknown command &quot;\\asdf&quot;."><code>\\asdf</code></span>',
      );
      assert.equal(output[1], "<math><mi>x</mi></math>");
    });
    it("should throw an error on an invalid snippets array", function () {
      const converter = new LatexToMathML({});
      assert.throws(() => {
        // @ts-expect-error
        converter.convert_all([{ latex: 42, displaystyle: false }]);
      }, { message: /must be of type string/ });
    });
  });
  describe("Throwing an error", function () {
    it("should throw on error", function () {
      const converter = new LatexToMathML({});
      const latex = "\\asdf";
      const displaystyle = false;
      assert.throws(() => {
        converter.convert_with_local_state(latex, displaystyle);
      }, { message: /Unknown command "\\asdf"./ });
    });
  });
  describe("Showing error reports", function () {
    it("should show a report", function () {
      const converter = new LatexToMathML({});
      const latex = "\\begin{foobar}";
      const displaystyle = false;
      assert.throws(
        () => {
          converter.convert_with_local_state(latex, displaystyle);
        },
        (e) => {
          assert.ok(e instanceof LatexError);
          assert.equal(
            e.report,
            `Error: Unknown environment "foobar".
   ╭─[ input:1:7 ]
   │
 1 │ \\begin{foobar}
   │       ────┬───  
   │           ╰───── unknown environment
───╯
`,
          );
          return true;
        },
      );
    });
  });
});
