//! Convert LaTeX math to MathML Core.
//!
//! For more background on what that means and on what to do with the resulting MathML code,
//! see the repo's README: <https://github.com/tmke8/math-core>
//!
//! # Usage
//!
//! The main struct of this library is [`LatexToMathML`]. In order to use the library, create an
//! instance of this struct and then call one of the convert functions. The constructor of the
//! struct expects a config object in the form of an instance of [`MathCoreConfig`].
//!
//! Basic use looks like this:
//!
//! ```rust
//! use math_core::{LatexToMathML, MathCoreConfig, MathDisplay};
//!
//! let latex = r#"\erf ( x ) = \frac{ 2 }{ \sqrt{ \pi } } \int_0^x e^{- t^2} \, dt"#;
//! let config = MathCoreConfig::default();
//! let converter = LatexToMathML::new(config, vec![]).unwrap();
//! let result = converter.convert_with_local_state(latex, MathDisplay::Block).unwrap();
//! println!("{}", result.mathml);
//! ```
//! See also the [`DocumentConverter`] struct (created by [`LatexToMathML::document_converter`]),
//! which converts all equations in a document, such that equation numbers, labels and global
//! definitions are carried over from one equation to the next.
//!
//! # Features
//!
//! - `std` (enabled by default): Uses the Rust standard library. Disabling this feature (with
//!   `default-features = false`) makes the crate `no_std`; the `alloc` crate is still required.
//!   Note that disabling `std` also disables some speedups in dependencies (e.g. `memchr` then
//!   can no longer use runtime CPU feature detection).
//! - `serde`: With this feature, `MathCoreConfig` implements serde's `Serialize` and
//!   `Deserialize`.
//! - `ariadne`: Adds `LatexError::to_report()`, which converts an error into an
//!   [`ariadne`](https://docs.rs/ariadne) report for pretty-printing the error together with a
//!   source code snippet. The `ariadne` crate itself requires `std`, so this feature is not
//!   usable on `no_std` targets.
//!
#![cfg_attr(not(any(feature = "std", test)), no_std)]

extern crate alloc;

mod atof;
mod character_class;
mod color_defs;
mod commands;
mod custom_cmds;
mod environments;
mod error;
mod global_state;
mod html_utils;
mod interactive;
mod lexer;
mod parser;
mod predefined;
mod semantic;
mod specifications;
mod split_on_ascii;
mod string_pool;
mod text_parser;
mod token;
mod token_queue;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

use kstring::KString;
use rustc_hash::FxBuildHasher;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

/// Hash map with a fast, non-cryptographic hasher, backed by `hashbrown` so it works in `no_std`.
pub(crate) type FxHashMap<K, V> = hashbrown::HashMap<K, V, FxBuildHasher>;

pub use mathml_renderer::ast::{CssClassNames, Indentation, Warnings};
use mathml_renderer::{
    arena::Arena,
    ast::{Emitter, Node},
    fmt::new_line_and_indent,
};

pub use self::error::LatexError;
pub use self::interactive::InteractiveDocument;
use self::{
    commands::resolve_builtin_cmd,
    custom_cmds::{CmdSource, CustomCmds, RecordedToken, is_valid_macro_name},
    error::LatexErrKind,
    global_state::GlobalState,
    lexer::{Lexer, LexerOutput},
    parser::Parser,
    token::Token,
};

/// Display mode for the LaTeX math equations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathDisplay {
    /// For inline equations, like those in `$...$` in LaTeX.
    Inline,
    /// For block equations (or "display style" equations), like those in `$$...$$` in LaTeX.
    Block,
}

/// Configuration for pretty-printing the MathML output.
///
/// Pretty-printing means that newlines and indentation is added to the MathML output, to make it
/// easier to read.
#[derive(Debug, Clone, Copy, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
#[non_exhaustive]
pub enum PrettyPrint {
    /// Never pretty print.
    #[default]
    Never,
    /// Always pretty print.
    Always,
    /// Pretty print for block equations only.
    Auto,
}

/// Configuration for using Unicode symbols in the MathML output.
///
/// LaTeX commands like `\coloneqq` can be rendered in MathML either using dedicated Unicode symbols
/// (in this case, `\coloneqq` would be rendered as `≔`) or using a combination of more basic
/// symbols (in this case, `\coloneqq` would be rendered as a combination of `:` and `=`).
/// The former is preferable in terms of semantics but can look a little different from the LaTeX
/// output, while the latter is more faithful to the LaTeX output but can be less semantically
/// clear.
#[derive(Debug, Clone, Copy, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
#[non_exhaustive]
pub enum UnicodeSubstitution {
    /// Never subtitute a set of symbols with their Unicode equivalents.
    Never,
    /// Substitute whenever the LaTeX package `unicode-math` would substitute, which is a good
    /// middle ground between semantics and faithfulness to the LaTeX output.
    #[default]
    Conventional,
    // /// Substitute whenever there is a Unicode equivalent, even if the `unicode-math` package
    // /// does not do so.
    // Aggressive,
}

/// The maximum number of custom command expansions allowed in one snippet.
///
/// Names are resolved when a command is expanded, so a definition may refer to itself, directly or
/// through other definitions, and expanding it would never end. Rather than detecting that, we
/// simply stop after this many expansions, as LaTeX and KaTeX do.
///
/// The default is 1000, which is the same limit that KaTeX uses for its `maxExpand` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize), serde(transparent))]
pub struct MaxExpansions(pub u32);

impl Default for MaxExpansions {
    fn default() -> Self {
        MaxExpansions(1000)
    }
}

/// The maximum parser recursion depth allowed in one snippet.
///
/// Prevents deeply nested expressions (including through custom commands, `\sqrt[...]`,
/// `\left...\right`, environments, or bounds) from overflowing the call stack.
///
/// This counts the recursive calls of the parser, not the levels of nesting in the input. One level
/// of nesting takes two or three such calls: two for `{...}` and `\left...\right`, for example, and
/// three for `\frac{...}{...}`, `x^{...}` and environments. The default thus allows for about 20
/// nested fractions.
///
/// The default is 64, which keeps recursive parsing safely within Rust's default 2 MiB test-thread
/// stack even in unoptimized debug builds (where `parse_one_token` frames are large). If you raise
/// the limit, make sure that the stack is large enough; overflowing it aborts the process.
/// Rendering needs stack space as well: function names like `\sin` can add several more levels of
/// nesting to the output at every level of nesting in the input, so raising the limit also raises
/// the stack space needed for rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize), serde(transparent))]
pub struct MaxDepth(pub u32);

impl Default for MaxDepth {
    fn default() -> Self {
        MaxDepth(64)
    }
}

/// Which equations get an equation number.
///
/// This mirrors the [`tags` option of MathJax](https://docs.mathjax.org/en/latest/options/input/tex.html),
/// except that the default here is `Ams`, whereas MathJax defaults to `"none"`.
///
/// The strategy only decides which equations are numbered *automatically*. A number which is
/// set by hand with `\tag` or `\tag*` is shown with every strategy, and it can be set for every
/// block equation ([`MathDisplay::Block`]), whether it uses one of the environments below or
/// not. Inline equations cannot have a number.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
#[non_exhaustive]
pub enum TaggingStrategy {
    /// Equations are numbered as the AMSmath package would do: the environments `equation`,
    /// `align`, `gather` and `multline` are numbered, their starred variants are not.
    #[default]
    Ams,
    /// No equation is numbered automatically; environments like `equation` and `align` behave
    /// like their starred variants.
    None,
    /// Like `Ams`, but in addition every block equation is numbered which isn't one of the
    /// environments above (starred or not), as if it had been wrapped in
    /// `\begin{equation}...\end{equation}`. As in that environment, `\notag` suppresses the
    /// number.
    All,
}

/// Configuration object for the LaTeX to MathML conversion.
///
/// # Example usage
///
/// ```rust
/// use math_core::{MathCoreConfig, PrettyPrint};
///
/// // Default values
/// let config = MathCoreConfig::default();
///
/// // Specifying pretty-print behavior and enabling annotations
/// let config = MathCoreConfig {
///     pretty_print: PrettyPrint::Always,
///     annotation: true,
///     ..Default::default()
///  };
/// ```
///
#[derive(Debug, Default, Clone)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(default, rename_all = "kebab-case"))]
pub struct MathCoreConfig {
    /// A configuration for pretty-printing the MathML output. See [`PrettyPrint`] for details.
    pub pretty_print: PrettyPrint,
    /// If `true`, include `xmlns="http://www.w3.org/1998/Math/MathML"` in the `<math>` tag.
    pub xml_namespace: bool,
    /// If `true`, unknown commands will be rendered as red text in the output, instead of
    /// returning an error.
    pub ignore_unknown_commands: bool,
    /// If `true`, wrap the MathML output in `<semantics>` tags with an
    /// `<annotation encoding="application/x-tex">` child containing the original LaTeX source.
    pub annotation: bool,
    /// If `true`, allow rendering commands that produce MathML Core output that is unreliably
    /// rendered by browsers.
    pub allow_unreliable_rendering: bool,
    /// If `true`, run the conversion in the global group, which means that commands defined at
    /// the top level of a snippet with `\newcommand` (and related commands) stay defined for the
    /// snippets which come after it.
    ///
    /// If `false` (the default), such definitions are local to the snippet which contains them.
    /// This matches LaTeX, where constructs like `\begin{equation}` and `$$` open a local group,
    /// and it matches the default behavior of KaTeX.
    pub global_group: bool,
    /// If not `UnicodeSubstitution::Never`, substitute certain LaTeX commands with their Unicode
    /// equivalents in the MathML output.
    pub unicode_substitution: UnicodeSubstitution,
    /// CSS class names for various elements in the output.
    pub css_classes: CssClassNames,
    /// The indentation unit used when pretty-printing the MathML output. Either a number of spaces
    /// (e.g. `2`) or the string `"tab"` for a tab character. See [`Indentation`].
    pub indentation: Indentation,
    /// How many custom commands may be expanded in one snippet before the conversion gives up.
    /// See [`MaxExpansions`].
    pub max_expansions: MaxExpansions,
    /// Maximum parser recursion depth allowed in one snippet before giving up.
    /// See [`MaxDepth`].
    pub max_depth: MaxDepth,
    /// Add this string to the start of every generated `id` attribute.
    /// This is *not* URL escaped. Use the
    /// [percent-encoding](https://crates.io/crates/percent-encoding) crate if you need to.
    pub id_prefix: String,
    /// Which equations get an equation number. See [`TaggingStrategy`].
    pub tags: TaggingStrategy,
}

/// Subset of `MathCoreConfig` relevant for the parser.
#[derive(Debug, Default)]
struct ParserConfig {
    custom_cmds_from_cfg: CustomCmds,
    ignore_unknown_commands: bool,
    allow_unreliable_rendering: bool,
    global_group: bool,
    unicode_substitution: UnicodeSubstitution,
    max_expansions: MaxExpansions,
    max_depth: MaxDepth,
    tags: TaggingStrategy,
}

/// Subset of `MathCoreConfig` relevant for the emitter.
#[derive(Debug, Default)]
struct EmitterConfig {
    pretty_print: PrettyPrint,
    xml_namespace: bool,
    annotation: bool,
    css_classes: CssClassNames,
    indentation: Indentation,
    id_prefix: String,
}

impl From<MathCoreConfig> for EmitterConfig {
    fn from(config: MathCoreConfig) -> Self {
        // FIXME: can we use a macro here to avoid repeating the field names?
        Self {
            pretty_print: config.pretty_print,
            xml_namespace: config.xml_namespace,
            annotation: config.annotation,
            css_classes: config.css_classes,
            indentation: config.indentation,
            id_prefix: config.id_prefix,
        }
    }
}

type ParseResult<T> = Result<T, Box<LatexError>>;

/// The error type returned when parsing a custom macro definition fails. Contains the parsing
/// error, the index of the macro definition in the `macros` vector and the macro definition itself.
pub type MacroParseError = (Box<LatexError>, usize, String);

/// A converter that transforms LaTeX math equations into MathML Core.
#[derive(Debug, Default)]
pub struct LatexToMathML {
    emitter_cfg: EmitterConfig,
    state: GlobalState,
    parser_cfg: ParserConfig,
}

impl LatexToMathML {
    /// Create a new `LatexToMathML` converter with the given configuration.
    ///
    /// `macros` is a vector of tuples, where each tuple contains a macro name and its definition.
    /// A macro may use another macro of this list, no matter which of the two comes first.
    ///
    /// This function returns an error if the custom macros in the given configuration could not
    /// be parsed. The error contains the parsing error, the macro index and the macro definition
    /// that caused the error.
    ///
    /// # Example usage
    ///
    /// ```rust
    /// use math_core::{LatexToMathML, MathCoreConfig, PrettyPrint};
    ///
    /// let config = MathCoreConfig {
    ///     pretty_print: PrettyPrint::Auto,
    ///     ..Default::default()
    /// };
    /// let macros = vec![
    ///     ("d".to_string(), r"\mathrm{d}".to_string()),
    ///     ("bb".to_string(), r"\mathbb{#1}".to_string()), // with argument
    /// ];
    /// let converter = LatexToMathML::new(config, macros).unwrap();
    /// ```
    pub fn new(
        config: MathCoreConfig,
        macros: Vec<(String, String)>,
    ) -> Result<Self, MacroParseError> {
        let custom_cmds = parse_custom_commands(
            macros,
            config.unicode_substitution,
            config.allow_unreliable_rendering,
        )?;
        let parser_cfg = ParserConfig {
            custom_cmds_from_cfg: custom_cmds,
            ignore_unknown_commands: config.ignore_unknown_commands,
            allow_unreliable_rendering: config.allow_unreliable_rendering,
            global_group: config.global_group,
            unicode_substitution: config.unicode_substitution,
            max_expansions: config.max_expansions,
            max_depth: config.max_depth,
            tags: config.tags,
        };
        Ok(Self {
            emitter_cfg: EmitterConfig::from(config),
            state: GlobalState::default(),
            parser_cfg,
        })
    }

    /// Convert LaTeX to MathML with a global equation counter.
    ///
    /// Prefer to use a [`DocumentConverter`] instead, which [`Self::document_converter`]
    /// creates; see below for why.
    ///
    /// For basic usage, see the documentation of [`Self::convert_with_local_state`].
    ///
    /// This conversion function maintains state, in order to count equations correctly across
    /// different calls to this function.
    ///
    /// The counter can be reset with [`Self::reset_global_state`].
    ///
    /// As this method needs `&mut self`, one converter can only work on one document at a
    /// time. To convert several documents with the same converter settings, possibly in parallel,
    /// use [`Self::document_converter`] instead, which only needs `&self`.
    pub fn convert_with_global_state(
        &mut self,
        latex: &str,
        display: MathDisplay,
    ) -> Result<ConvertResult, Box<LatexError>> {
        convert(
            latex,
            display,
            &self.parser_cfg,
            &mut self.state,
            &self.emitter_cfg,
        )
    }

    /// Convert LaTeX to MathML.
    ///
    /// The second argument specifies whether it is inline-equation or block-equation.
    ///
    /// ```rust
    /// use math_core::{LatexToMathML, MathCoreConfig, MathDisplay};
    ///
    /// let latex = r#"(n + 1)! = \Gamma ( n + 1 )"#;
    /// let config = MathCoreConfig::default();
    /// let converter = LatexToMathML::new(config, vec![]).unwrap();
    /// let result = converter.convert_with_local_state(latex, MathDisplay::Inline).unwrap();
    /// println!("{}", result.mathml);
    ///
    /// let latex = r#"x = \frac{ - b \pm \sqrt{ b^2 - 4 a c } }{ 2 a }"#;
    /// let result = converter.convert_with_local_state(latex, MathDisplay::Block).unwrap();
    /// println!("{}", result.mathml);
    /// ```
    ///
    pub fn convert_with_local_state(
        &self,
        latex: &str,
        display: MathDisplay,
    ) -> Result<ConvertResult, Box<LatexError>> {
        let mut state = GlobalState::default();
        convert(
            latex,
            display,
            &self.parser_cfg,
            &mut state,
            &self.emitter_cfg,
        )
    }

    /// Reset the equation counter, the label map and the commands defined with `\newcommand`.
    ///
    /// This should normally be done at the beginning of a new document or section.
    ///
    /// This only affects [`Self::convert_with_global_state`]; a [`DocumentConverter`] has its
    /// own state.
    pub fn reset_global_state(&mut self) {
        self.state.equation_count = 0;
        self.state.label_map.clear();
        self.state.custom_cmds.clear();
    }

    /// Create a [`DocumentConverter`], which converts the equations of one document with this
    /// converter.
    ///
    /// The `DocumentConverter` starts with a fresh state (no equations numbered yet, no labels
    /// and no definitions from the document). It neither uses nor modifies the state of
    /// [`Self::convert_with_global_state`].
    pub fn document_converter(&self) -> DocumentConverter<'_> {
        DocumentConverter {
            global_state: GlobalState::default(),
            converter: self,
        }
    }

    /// Convert a collection of LaTeX snippets to MathML.
    ///
    /// This method handles *forward references* correctly, meaning that if an earlier snippet
    /// contains a reference to an equation in a later snippet, the reference will be resolved
    /// correctly. However, in order to achieve this, all snippets need to be parsed first and can
    /// only then be emitted. This means you have to first extract all LaTeX snippets from your
    /// document and then call this method with the whole set.
    pub fn convert_all<S: AsRef<str>>(
        &self,
        snippets: &[(S, MathDisplay)],
    ) -> Vec<Result<ConvertResult, Box<LatexError>>> {
        let mut state = GlobalState::default();
        let arena = Arena::new();
        let ast_vec: Vec<ParseResult<(Vec<&Node<'_>>, &str, MathDisplay)>> = snippets
            .iter()
            .map(|(latex, display)| {
                let latex = latex.as_ref();
                parse(latex, &arena, &self.parser_cfg, &mut state, *display)
                    .map(|ast| (ast, latex, *display))
            })
            .collect::<Vec<_>>();
        ast_vec
            .into_iter()
            .map(|ast_result| {
                ast_result.map(|(ast, latex, display)| {
                    emit(
                        ast,
                        latex,
                        display,
                        &state.label_map,
                        &arena,
                        &self.emitter_cfg,
                    )
                    .0
                })
            })
            .collect()
    }
}

/// A converter for the equations of one document.
///
/// In a document, the equations can depend on each other: equations are numbered in order, a
/// `\label` defined in one equation can be referred to in later ones, and a command defined
/// with `\gdef` (or with `\newcommand`, when [`global_group`](MathCoreConfig::global_group) is
/// set) stays defined for the equations after its definition. `DocumentConverter` keeps track
/// of all of this state across the calls to [`convert`](Self::convert). The equations of a
/// document are passed to it in the order in which they appear in the document.
///
/// A `DocumentConverter` is created with [`LatexToMathML::document_converter`] and borrows the
/// [`LatexToMathML`] it was created from. Multiple `DocumentConverter`s can be created at the same
/// time.
///
/// A reference to an equation which comes *later* in the document can't be resolved this way;
/// for that, see [`LatexToMathML::convert_all`].
///
/// # Example
///
/// ```rust
/// use math_core::{LatexToMathML, MathCoreConfig, MathDisplay};
///
/// let converter = LatexToMathML::new(MathCoreConfig::default(), vec![]).unwrap();
/// let equation = |body: &str| format!(r"\begin{{equation}}{body}\end{{equation}}");
///
/// let mut doc = converter.document_converter();
/// let eq1 = doc.convert(&equation("a = 1"), MathDisplay::Block).unwrap();
/// let eq2 = doc.convert(&equation("b = 2"), MathDisplay::Block).unwrap();
/// assert!(eq1.mathml.contains("(1)"));
/// assert!(eq2.mathml.contains("(2)"));
///
/// // Another document, converted with the same converter, starts counting from the beginning.
/// let mut other_doc = converter.document_converter();
/// let eq1 = other_doc.convert(&equation("c = 3"), MathDisplay::Block).unwrap();
/// assert!(eq1.mathml.contains("(1)"));
/// ```
#[derive(Debug)]
pub struct DocumentConverter<'a> {
    global_state: GlobalState,
    converter: &'a LatexToMathML,
}

impl DocumentConverter<'_> {
    /// Convert the next equation of the document from LaTeX to MathML.
    ///
    /// The second argument specifies whether it is an inline equation or a block equation.
    pub fn convert(
        &mut self,
        latex: &str,
        display: MathDisplay,
    ) -> Result<ConvertResult, Box<LatexError>> {
        convert(
            latex,
            display,
            &self.converter.parser_cfg,
            &mut self.global_state,
            &self.converter.emitter_cfg,
        )
    }
}

fn convert(
    latex: &str,
    display: MathDisplay,
    parser_cfg: &ParserConfig,
    state: &mut GlobalState,
    flags: &EmitterConfig,
) -> Result<ConvertResult, Box<LatexError>> {
    let arena = Arena::new();
    let ast = parse(latex, &arena, parser_cfg, state, display)?;
    Ok(emit(ast, latex, display, &state.label_map, &arena, flags).0)
}

/// Emit the MathML for a parsed snippet.
///
/// The second return value says whether the output contains a reference to an equation, in
/// which case it depends on `label_map` and not just on the snippet itself.
fn emit(
    ast: Vec<&Node>,
    latex: &str,
    display: MathDisplay,
    label_map: &FxHashMap<KString, KString>,
    arena: &Arena,
    flags: &EmitterConfig,
) -> (ConvertResult, bool) {
    let mut output = String::new();
    output.push_str("<math");
    if flags.xml_namespace {
        output.push_str(" xmlns=\"http://www.w3.org/1998/Math/MathML\"");
    }
    if matches!(display, MathDisplay::Block) {
        output.push_str(" display=\"block\"");
    }
    output.push('>');

    let pretty_print = matches!(flags.pretty_print, PrettyPrint::Always)
        || (matches!(flags.pretty_print, PrettyPrint::Auto) && display == MathDisplay::Block);

    let base_indent = if pretty_print { 1 } else { 0 };
    let warnings: Warnings;
    let has_references: bool;
    if flags.annotation {
        let children_indent = if pretty_print { 2 } else { 0 };
        new_line_and_indent(&mut output, base_indent, flags.indentation);
        output.push_str("<semantics>");
        let node = parser::node_vec_to_node(arena, &ast);
        let mut emitter = Emitter::new(
            core::mem::take(&mut output),
            label_map,
            &flags.css_classes,
            flags.indentation,
            &flags.id_prefix,
        );
        let _ = emitter.emit(node, children_indent);
        warnings = emitter.warnings();
        has_references = emitter.has_references();
        output = emitter.into_string();
        new_line_and_indent(&mut output, children_indent, flags.indentation);
        output.push_str("<annotation encoding=\"application/x-tex\">");
        html_utils::escape_html_content(&mut output, latex);
        output.push_str("</annotation>");
        new_line_and_indent(&mut output, base_indent, flags.indentation);
        output.push_str("</semantics>");
    } else {
        let mut emitter = Emitter::new(
            core::mem::take(&mut output),
            label_map,
            &flags.css_classes,
            flags.indentation,
            &flags.id_prefix,
        );
        for node in ast {
            // We ignore the result of `emit` here, because the only possible error is a formatting
            // error when writing to the string, but `String`'s `write_str` implementation never
            // returns an error.
            let _ = emitter.emit(node, base_indent);
        }
        warnings = emitter.warnings();
        has_references = emitter.has_references();
        output = emitter.into_string();
    }
    if pretty_print {
        output.push('\n');
    }
    output.push_str("</math>");
    let result = ConvertResult {
        mathml: output,
        warnings,
    };
    (result, has_references)
}

/// The result of a LaTeX to MathML conversion.
#[derive(Debug)]
pub struct ConvertResult {
    pub mathml: String,
    pub warnings: Warnings,
}

fn parse<'arena>(
    latex: &'arena str,
    arena: &'arena Arena,
    parser_cfg: &'arena ParserConfig,
    state: &mut GlobalState,
    display: MathDisplay,
) -> Result<Vec<&'arena Node<'arena>>, Box<LatexError>> {
    let lexer = Lexer::new(latex);
    let mut p = Parser::new(lexer, arena, parser_cfg, state, display)?;
    let nodes = p.parse()?;
    let nodes = semantic::enrich(arena, &nodes);
    p.number_top_level(nodes)
}

/// Read the macros of the configuration into a store of custom commands.
///
/// As in a body recorded from a `\newcommand`, every command is kept as a
/// [`RecordedToken::CommandName`] and only resolved when the macro is used. A macro may
/// therefore refer to a command which is not defined here at all, and in particular to another
/// macro of the configuration, no matter in which order the two are given. Once all macros have
/// been read, every one of those references must point at something, which is what the final
/// check is for; a document definition, which has no such point in time, is only checked when
/// it is used.
fn parse_custom_commands(
    macros: Vec<(String, String)>,
    unicode_substitution: UnicodeSubstitution,
    allow_unreliable_rendering: bool,
) -> Result<CustomCmds, MacroParseError> {
    let mut custom_cmds = CustomCmds::with_capacity(macros.len());
    // The names which have to be defined by the time all macros have been read, together with
    // the macro they appear in and their position within its definition.
    let mut unresolved: Vec<(usize, KString, Range<usize>)> = Vec::new();
    let mut body = Vec::new();
    let parser_cfg = ParserConfig {
        unicode_substitution,
        allow_unreliable_rendering,
        ..Default::default()
    };
    // The definitions are kept around, because the check at the end has to be able to report
    // the one which contains an unresolved name.
    let mut definitions: Vec<String> = Vec::with_capacity(macros.len());
    for (idx, (name, definition)) in macros.into_iter().enumerate() {
        if !is_valid_macro_name(name.as_str()) {
            return Err((
                Box::new(LatexError(0..0, LatexErrKind::InvalidMacroName(name))),
                idx,
                definition,
            ));
        }

        body.clear();
        let mut num_args = 0;
        let mut first_class: Option<character_class::Class> = None;
        let result = 'body: {
            let mut lexer = Lexer::new(definition.as_str());
            loop {
                match lexer.next_token() {
                    Ok(lexer_output) => {
                        let token = match lexer_output {
                            LexerOutput::CommandName(cmd_name, span) => {
                                // We resolve the command here only to know whether it *can* be
                                // resolved and to know its class. The actual resolution is done
                                // when the macro is used.
                                if let Some(resolved) = resolve_builtin_cmd(&parser_cfg, cmd_name) {
                                    if first_class.is_none() {
                                        first_class = resolved.class();
                                    }
                                } else {
                                    unresolved.push((
                                        idx,
                                        KString::from_ref(cmd_name),
                                        span.into(),
                                    ));
                                }
                                body.push(RecordedToken::CommandName(KString::from_ref(cmd_name)));
                                continue;
                            }
                            LexerOutput::Token(tokspan) => tokspan.into_token(),
                        };
                        match token {
                            Token::Eoi => break,
                            Token::CustomCmdArgInput(n) => {
                                if n >= num_args {
                                    num_args = n + 1;
                                }
                                body.push(RecordedToken::Token(Token::CustomCmdArg(n)));
                            }
                            tok => {
                                if first_class.is_none() {
                                    first_class = tok.class();
                                }
                                body.push(RecordedToken::Token(tok))
                            }
                        }
                    }
                    Err(err) => {
                        break 'body Err(err);
                    }
                }
            }
            Ok(())
        };

        if let Err(err) = result {
            return Err((err, idx, definition));
        }
        custom_cmds.insert(name.as_str(), num_args, &body, first_class);
        // The lexer, which borrows the definition, is gone by now.
        definitions.push(definition);
    }
    // Now that all macros are known, every name which none of them defines is an error.
    for (idx, name, span) in unresolved {
        if custom_cmds.get(&name, CmdSource::Config).is_none() {
            let err = Box::new(LatexError(span, LatexErrKind::UnknownCommand(name)));
            return Err((err, idx, definitions.swap_remove(idx)));
        }
    }
    Ok(custom_cmds)
}
