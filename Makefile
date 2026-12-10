WASM_TARGET := web
PACKAGE := math-core-wasm
PKG_DIR := playground/pkg
INTERACTIVE_PKG_DIR := playground/interactive/pkg
FLAGS :=

WASM_FILE := $(subst -,_,$(PACKAGE)).wasm
BINDGEN_OUTPUT := $(subst -,_,$(PACKAGE))_bg.wasm

SUBSET_OTF := playground/fonts/NewCMMath-Book-prime-roundhand-vec-subset.otf
SUBSET_WOFF2 := playground/fonts/NewCMMath-Book-prime-roundhand-vec-subset.woff2
SOURCE_OTF := playground/fonts/NewCMMath-Book-prime-roundhand-vec.otf

.PHONY: playground interactive wasm bindgen optimize clean equationpage testpage comparison subset allsymbols

playground: wasm bindgen optimize playground/mathmlfixes.css $(SUBSET_WOFF2)

playground/mathmlfixes.css: css/mathmlfixes.css
	cp $< $@

# The playground for interactive documents, in `playground/interactive`, uses the npm package
# `math-core-web-interactive` from `javascript/web-interactive/`, which includes the
# `InteractiveDocument` class; the binary for `playground` is built without it, to keep it small.
# The page shares the fonts and the CSS of the playground.
interactive: playground/mathmlfixes.css $(SUBSET_WOFF2)
	cd javascript/web-interactive && npm run build
	rm -rf $(INTERACTIVE_PKG_DIR)
	cp -R javascript/web-interactive/dist $(INTERACTIVE_PKG_DIR)

wasm:
	cargo build \
		--release \
		--target wasm32-unknown-unknown \
		--package $(PACKAGE) \
		--no-default-features \
		--features local-conversions

bindgen: wasm
	wasm-bindgen target/wasm32-unknown-unknown/release/$(WASM_FILE) \
		--out-dir $(PKG_DIR) \
		--target $(WASM_TARGET) \
		$(FLAGS)

optimize: bindgen
	wasm-opt $(PKG_DIR)/$(BINDGEN_OUTPUT) -Os -o $(PKG_DIR)/$(BINDGEN_OUTPUT).tmp
	mv $(PKG_DIR)/$(BINDGEN_OUTPUT).tmp $(PKG_DIR)/$(BINDGEN_OUTPUT)

clean:
	rm -rf $(PKG_DIR)/*.wasm $(PKG_DIR)/*.js
	rm -rf $(INTERACTIVE_PKG_DIR)

equationpage: $(SUBSET_WOFF2)
	cargo run --example equations --package math-core > playground/equations.html

testpage: $(SUBSET_WOFF2)
	cargo run --example browser_test --package math-core > playground/test.html

comparison: $(SUBSET_WOFF2) playground/mathmlfixes.css
	cargo run --bin mathcore -- -c docs/mathcore.toml --inline-del ₮ --block-del ₮₮ --continue-on-error --quiet docs/comparison.html > playground/comparison.html
	cargo run --bin mathcore -- -c docs/unicode_math_symbols.toml --inline-open '\(' --inline-close '\)' --quiet docs/unicode-math-table.html > playground/unicode-math-table.html

allsymbols: scripts/all_symbols.txt

scripts/all_symbols.txt: crates/mathml-renderer/src/symbol.rs playground/index.html
	python3 scripts/generate_symbol_document.py

subset: $(SUBSET_WOFF2)

# `--name-IDs='*'` keeps the description and the license in the name table (IDs 10, 13 and
# 14), which hb-subset drops by default; they mark the font as a modified version, as the GUST
# Font License requires. The notice and the license texts are in `playground/fonts/` as well.
$(SUBSET_OTF): scripts/all_symbols.txt $(SOURCE_OTF)
	hb-subset \
		--output-file=$@ \
		--text-file=$< \
		--layout-features=ssty,kern,aalt \
		--name-IDs='*' \
		--desubroutinize \
		$(SOURCE_OTF)

$(SUBSET_WOFF2): $(SUBSET_OTF)
	woff2_compress $(SUBSET_OTF)
