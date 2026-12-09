# math-core-web

Convert LaTeX math to MathML Core in the browser, or in any application which is put together by
a bundler (like an Obsidian plugin).

This package contains the `InteractiveDocument` class, for documents whose math changes over
time: it keeps all math snippets of a document, and when a snippet is edited, it tells you which
snippets now have a different output, for example because an equation number has changed.

To keep the WASM binary small, the package contains nothing else beyond a minimal
`LatexToMathML` class. For conversions in Node.js, with the full `LatexToMathML` class, use the
package [`math-core`](https://www.npmjs.com/package/math-core).

## Installation

```bash
npm i math-core-web
```

## Loading the WASM module

The module must be initialized once, before anything else is used.

In the browser, the default export loads `math_core_bg.wasm` from next to `math_core.js`:

```javascript
import init, { InteractiveDocument } from "math-core-web";

await init();
```

When the application is bundled into a single file, include the bytes of the WASM file in the
bundle and pass them to `initSync`. With esbuild, for example, use the `binary` loader
(`loader: { ".wasm": "binary" }`):

```javascript
import { initSync, InteractiveDocument } from "math-core-web";
import wasmBytes from "math-core-web/math_core_bg.wasm";

initSync({ module: wasmBytes });
```

## Usage

```javascript
const doc = new InteractiveDocument({});

// Put snippets into the document: the reference comes before the equation it refers to.
doc.splice(0, 0, [
  { latex: "\\eqref{eq:euler}", displayStyle: false },
  { latex: "\\begin{equation}e^{i\\pi} + 1 = 0\\label{eq:euler}\\end{equation}", displayStyle: true },
]);
doc.get(0); // A link to equation (1).

// Add a numbered equation in front of the labelled one.
const changed = doc.insert(1, "\\begin{equation}a = b\\end{equation}", true);
// `changed` is [0, 1, 2]: the new snippet, the equation which is now number (2), and the
// reference to it.
for (const index of changed) {
  render(index, doc.get(index));
}
```

## API

### `InteractiveDocument`

```typescript
new InteractiveDocument(options: MathCoreOptions)
```

The options are the same as those of the `math-core` package; see
[its documentation](https://github.com/tmke8/math-core/tree/main/nodejs#api-reference).
`throwOnError` decides what `get` does for a snippet which could not be converted; editing the
document never throws because of such a snippet.

All methods which edit the document return the indices of the snippets whose output has changed,
in ascending order, as they are after the edit. A `RangeError` is thrown for an index which is out
of range.

- `length: number` — The number of snippets in the document.
- `splice(start: number, deleteCount: number, snippets: MathSnippet[]): Uint32Array` — Remove
  `deleteCount` snippets, starting with the one at `start`, and put `snippets` in their place, as
  `Array.prototype.splice` does. When several snippets change at once, a single call is faster
  than several, because the snippets which depend on them are converted only once. A
  `MathSnippet` is `{ latex: string, displayStyle: boolean }`.
- `insert(index: number, latex: string, displayStyle: boolean): Uint32Array` — Add a snippet in
  front of the one at `index`, or at the end if `index` is `length`.
- `replace(index: number, latex: string, displayStyle: boolean): Uint32Array` — Replace the
  snippet at `index`.
- `remove(index: number): Uint32Array` — Remove the snippet at `index`.
- `clear(): void` — Remove all snippets.
- `get(index: number): string` — The current MathML output of the snippet at `index`. For a
  snippet which could not be converted, this throws a `LatexError`, or returns the error as HTML
  if `throwOnError` is `false`.

### `LatexToMathML`

Only `convert_with_local_state(latex: string, displayStyle: boolean): string` is available, for
converting a single snippet on its own.

### `LatexError`

Has the same properties as in the `math-core` package, except that `report` is always
`undefined`.

## License

This project is licensed under the MIT License.
