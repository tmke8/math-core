use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::{mem, ops::Range};

use kstring::KString;
use mathml_renderer::{
    arena::{Arena, Buffer},
    ast::{AHref, MultiscriptPair, Node},
    attribute::{FracAttr, LetterAttr, MathSpacing, OpAttrs, OpRoles, RowAttrs, Style},
    length::{Length, LengthSet, LengthUnit},
    super_char::SuperChar,
    symbol::{self, OpCategory, OrdCategory, OrdLike, RelCategory},
    table::{Alignment, EquationTag, RowLabelInfo, TableCell, TableKind, TableRow},
};

use crate::{
    MathDisplay, ParserConfig, TaggingStrategy,
    atof::limited_float_parse,
    character_class::{
        Class, DelimiterSpacing, FenceOptions, MathVariant, ParenType, StretchableOp, Stretchy,
        fenced,
    },
    color_defs::get_color,
    custom_cmds::RecordedToken,
    environments::{
        CLOSE_BRACE, CLOSE_BRACKET, CLOSE_PAREN, Env, EnvState, EquationNumbering, OPEN_BRACE,
        OPEN_BRACKET, OPEN_PAREN,
    },
    error::{DelimiterModifier, LatexErrKind, LatexError, LimitedUsabilityToken, Place},
    global_state::GlobalState,
    lexer::{Lexer, recover_limited_ascii},
    predefined, semantic,
    specifications::{LatexUnit, parse_column_specification, parse_length_specification},
    split_on_ascii::split_on_ascii,
    text_parser::TextSnippet,
    token::{
        DefineMode, EndToken, InfixDelim, LimitsKind, MathClassKind, Mode, Operator, PhantomKind,
        PrimeDirection, PrimeKind, Span, TokSpan, Token, UnitKind, VerticalLineDef,
    },
    token_queue::{CmdArgs, MacroArgument, OneOrNone, TokenQueue},
};

const FULL_STOP_TOKEN: Token = Token::Letter('.', Mode::MathOrText);

pub(crate) struct Parser<'state, 'arena> {
    pub(super) tokens: TokenQueue<'state, 'arena>,
    pub(super) buffer: Buffer,
    pub(super) arena: &'arena Arena,
    state: ParserState<'arena>,
}

#[derive(Debug)]
struct ParserState<'arena> {
    /// The arguments of the custom command which is being expanded right now. They are only
    /// needed until the body has been queued, so this is really just a reusable buffer.
    cmd_args: CmdArgs<'arena>,
    transform: Option<MathVariant>,
    /// `true` if the boundaries at the end of a sequence are not real boundaries;
    /// this is not the case for style-only rows.
    /// This is currently a hack, which should be replaced by a more robust solution later.
    right_boundary_hack: bool,
    env: EnvState,
    /// The numbering of the equation, which only a block equation has.
    numbering: Option<EquationNumbering<'arena>>,
    /// The current style (display/text/script/scriptscript) for the surrounding group.
    style: Style,
    /// Whether a display environment like `align` may begin at the current position.
    display_env: DisplayEnvPermission,
    /// The current meaning of the character `|`, which `\set`, `\Set` and `\Braket` change.
    vertical_line_def: Option<VerticalLineDef>,
    /// How many more custom commands may be expanded before we give up.
    ///
    /// Names are resolved when a command is expanded, so a definition may refer to itself,
    /// directly or through other definitions, and expanding it would never end. Rather than
    /// detecting that, we simply stop after a while, as LaTeX and KaTeX do. How long that
    /// takes is configurable; see [`crate::MaxExpansions`].
    expansions_left: u32,
    /// How many more levels the parser may recurse before we give up, so that deeply nested
    /// input can't overflow the call stack. The limit is configurable; see [`crate::MaxDepth`].
    depth_left: u32,
}

/// Whether a display environment (see [`Env::is_display_env`]) may begin at the current
/// position.
///
/// Such an environment has to be the only content of a block equation. Nothing but
/// definitions (`\newcommand`, `\def`, `\let`) and other tokens without any effect on what
/// follows may come before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisplayEnvPermission {
    /// We are at the very start of a block equation.
    Allowed,
    /// We are in a block equation, but its start lies behind us.
    NotAtStart,
    /// We are in an inline equation, which cannot contain display environments at all.
    InlineMath,
}

impl DisplayEnvPermission {
    /// Record that the start of the equation lies behind us, and return the permission as it
    /// was up to now.
    #[inline]
    fn pass_start(&mut self) -> Self {
        let old = *self;
        if old == DisplayEnvPermission::Allowed {
            *self = DisplayEnvPermission::NotAtStart;
        }
        old
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SequenceEnd {
    EndToken(EndToken),
    AnyEndToken,
    /// A cell of a table-like environment, which ends at the next `&`, `\\` or `\end{...}`.
    TableCell,
}

impl SequenceEnd {
    #[inline]
    fn matches(self, other: &Token, env: EnvState) -> bool {
        match self {
            SequenceEnd::EndToken(token) => token.matches(other),
            SequenceEnd::TableCell => match other {
                Token::End(_) => true,
                // Where `&` is not allowed, it is left to `parse_token`, which reports the error.
                Token::NewColumn => env.allow_columns,
                // Where `\\` is not meaningful, it is ignored.
                Token::NewLine => env.meaningful_newlines,
                _ => false,
            },
            SequenceEnd::AnyEndToken => match other {
                Token::Eoi
                | Token::GroupEnd
                | Token::End(_)
                | Token::Right
                | Token::NewColumn
                // The enclosing sequence owns the full numerator, including
                // any nodes before the style or color switch.
                | Token::InfixGenFrac { .. } => true,
                // Where `\\` is not meaningful, it is ignored, so a switch like `\color`
                // continues past it.
                Token::NewLine => env.meaningful_newlines,
                _ => false,
            },
        }
    }

    /// The end token which is reported if the input ends before this sequence does.
    #[inline]
    fn end_token(self) -> Option<EndToken> {
        match self {
            SequenceEnd::EndToken(token) => Some(token),
            SequenceEnd::AnyEndToken => None,
            SequenceEnd::TableCell => Some(EndToken::End),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseAs {
    /// A sequence starts with a fresh sequence state.
    Sequence,
    /// A continued sequence keeps the previous sequence state even if a new group is
    /// started.
    ContinueSequence,
    /// For an `Arg`, all spacing is ignored, so we may as well leave it with default spacing.
    Arg,
    /// For an `ArgWithSpace`, spacing is not ignored.
    ///
    /// In practice the spacing of such an argument needs to be zero. Such an argument is a math
    /// list of its own, like the content of a group: an unbraced `\boxed=` is spaced like
    /// `\boxed{=}`. So the single token is treated as if it were preceded by an opening brace and
    /// followed by a closing one, which leaves it without spacing on either side.
    ArgWithSpace,
}

impl ParseAs {
    #[inline]
    fn in_sequence(self) -> bool {
        matches!(self, ParseAs::Sequence | ParseAs::ContinueSequence)
    }

    /// Whether the spacing around the parsed token ends up being visible, which it is
    /// everywhere except in a plain `Arg`.
    #[inline]
    fn requires_spacing(self) -> bool {
        !matches!(self, ParseAs::Arg)
    }

    /// The class which a token parsed this way sees to its left when nothing else is known
    /// about what precedes it.
    #[inline]
    fn initial_prev_class(self) -> Class {
        match self {
            // The argument starts a math list of its own.
            ParseAs::ArgWithSpace => Class::Open,
            ParseAs::Sequence | ParseAs::ContinueSequence | ParseAs::Arg => Class::Default,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ControlFlow {
    SkipToken,
    ProcessToken,
}

/// What one token turned into.
enum Parsed<'arena> {
    Node(Class, &'arena Node<'arena>),
    /// We performed an expansion and the next token is the first token of the expansion.
    Expansion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundStarterKind {
    /// `_`
    Underscore,
    /// `^`
    Circumflex,
    /// `'` and Unicode friends
    Prime(PrimeKind),
}

pub(super) type ParseResult<T> = Result<T, Box<LatexError>>;

impl<'state, 'arena> Parser<'state, 'arena> {
    pub(crate) fn new(
        lexer: Lexer<'arena>,
        arena: &'arena Arena,
        parser_cfg: &'arena ParserConfig,
        global_state: &'state mut GlobalState,
        display: MathDisplay,
    ) -> ParseResult<Self> {
        let (style, display_env) = match display {
            MathDisplay::Inline => (Style::Text, DisplayEnvPermission::InlineMath),
            MathDisplay::Block => (Style::Display, DisplayEnvPermission::Allowed),
        };
        // A block equation as a whole can carry an equation number. It only gets one
        // automatically with `TaggingStrategy::All`; otherwise it has to be set with `\tag`.
        let numbering = matches!(display, MathDisplay::Block).then(|| {
            let automatic = matches!(parser_cfg.tags, TaggingStrategy::All);
            EquationNumbering::new(automatic, false)
        });
        let input_length = lexer.input_length();
        let tokens = TokenQueue::new(lexer, parser_cfg, global_state)?;
        Ok(Parser {
            tokens,
            buffer: Buffer::new(input_length),
            arena,
            state: ParserState {
                cmd_args: CmdArgs::default(),
                transform: None,
                right_boundary_hack: false,
                env: EnvState::default(),
                numbering,
                style,
                display_env,
                vertical_line_def: None,
                expansions_left: parser_cfg.max_expansions.0,
                depth_left: parser_cfg.max_depth.0,
            },
        })
    }

    /// Run `f` one recursion level deeper, and give up if that is deeper than allowed.
    ///
    /// Every function through which the parser recurses goes through this, so one level of
    /// nesting in the input takes up more than one level here; see [`crate::MaxDepth`].
    #[inline]
    fn with_depth<T>(
        &mut self,
        span: Span,
        f: impl FnOnce(&mut Self) -> ParseResult<T>,
    ) -> ParseResult<T> {
        let Some(left) = self.state.depth_left.checked_sub(1) else {
            let max_depth = self.tokens.stores.parser_cfg.max_depth.0;
            return Err(Box::new(LatexError(
                span.into(),
                LatexErrKind::NestingDepthExceeded(max_depth),
            )));
        };
        self.state.depth_left = left;
        let res = f(self);
        self.state.depth_left += 1;
        res
    }

    #[inline(never)]
    fn next_token(&mut self) -> ParseResult<TokSpan> {
        self.tokens.next()
    }

    /// Consume the `*` of a command with a starred variant, if it comes next.
    fn next_star(&mut self) -> ParseResult<bool> {
        let is_star = matches!(self.tokens.peek().token(), Token::MathOrTextMode(_, '*'));
        if is_star {
            self.next_token()?;
        }
        Ok(is_star)
    }

    #[inline]
    pub(crate) fn parse(&mut self) -> ParseResult<Vec<&'arena Node<'arena>>> {
        self.parse_sequence(SequenceEnd::EndToken(EndToken::Eoi), Class::Open, true)
    }

    /// Give the snippet as a whole an equation number, if it is to have one, by making it the
    /// only row of a numbered equation array, as if it were the content of an `equation`
    /// environment. Otherwise, the nodes are returned as they are.
    ///
    /// This is to be called with the result of [`Self::parse`]. Only a block equation can have
    /// a number, and only if it isn't a display environment, which takes care of the numbering
    /// itself. The number is either set with `\tag`, or, with [`TaggingStrategy::All`],
    /// assigned automatically.
    pub(crate) fn number_top_level(
        &mut self,
        nodes: Vec<&'arena Node<'arena>>,
    ) -> ParseResult<Vec<&'arena Node<'arena>>> {
        let span = self.tokens.peek().span();
        let Some(label_info) = self.finish_numbered_row(true, span)? else {
            return Ok(nodes);
        };
        let row = TableRow {
            label_info: Some(label_info),
            border_top: None,
            border_bottom: None,
            shove: None,
            cells: self
                .arena
                .alloc_table_cells(&[self.arena.push_slice(&nodes)]),
        };
        Ok(vec![self.commit(Node::Table {
            kind: TableKind::EquationArray(Alignment::Centered),
            rows: self.arena.alloc_table_rows(&[row]),
        })])
    }

    /// Parse a sequence of tokens, if the parser is not in an argument.
    ///
    /// Arguments bind tighter than some kinds of grouping, so, if in an argument,
    /// the sequence is empty.
    fn parse_sequence_if_in_sequence(
        &mut self,
        parse_as: ParseAs,
        span: Span,
        sequence_end: SequenceEnd,
        prev_class: Class,
        keep_end_token: bool,
    ) -> ParseResult<Vec<&'arena Node<'arena>>> {
        if !parse_as.in_sequence() {
            return Err(LatexError(span.into(), LatexErrKind::CannotBeUsedAsArgument).into());
        }
        self.parse_sequence(sequence_end, prev_class, keep_end_token)
    }

    /// Parse a sequence nested in a group (like `{...}`, `\left...\right` or `[...]`) until
    /// the given end token is encountered.
    ///
    /// Inside such a group, the `&` and `\\` of a surrounding table environment cannot be
    /// used.
    fn parse_nested_sequence(
        &mut self,
        end_token: EndToken,
        prev_class: Class,
        keep_end_token: bool,
    ) -> ParseResult<Vec<&'arena Node<'arena>>> {
        let old_nested = mem::replace(&mut self.state.env.nested, true);
        let nodes =
            self.parse_sequence(SequenceEnd::EndToken(end_token), prev_class, keep_end_token);
        self.state.env.nested = old_nested;
        nodes
    }

    /// Parse a sequence of tokens until the given end token is encountered.
    ///
    /// If `keep_end_token` is set to `true`, this function does not consume the end token.
    /// This is helpful in cases where the end token is used by the calling function to emit
    /// another node.
    fn parse_sequence(
        &mut self,
        sequence_end: SequenceEnd,
        prev_class: Class,
        keep_end_token: bool,
    ) -> ParseResult<Vec<&'arena Node<'arena>>> {
        let span = self.tokens.peek().span();
        self.with_depth(span, |this| {
            this.parse_sequence_inner(sequence_end, prev_class, keep_end_token)
        })
    }

    fn parse_sequence_inner(
        &mut self,
        sequence_end: SequenceEnd,
        prev_class: Class,
        keep_end_token: bool,
    ) -> ParseResult<Vec<&'arena Node<'arena>>> {
        let mut nodes = Vec::new();
        let mut infix_frac: Option<(Vec<&'arena Node<'arena>>, bool, Option<InfixDelim>)> = None;

        let mut prev_class = prev_class;
        let old_tf = self.state.transform;
        let old_style = self.state.style;

        // Because we don't want to consume the end token, we just peek here.
        while !sequence_end.matches(self.tokens.peek().token(), self.state.env) {
            // Check whether we need to collect letters.
            let (class, target) = if let Some(collected) = self.merge_and_transform_letters()? {
                collected
            } else {
                // Get the current token.
                let cur_tokloc = self.next_token();
                if let Ok(tokloc) = &cur_tokloc {
                    match self.handle_tokens_without_output(
                        tokloc,
                        sequence_end,
                        &mut nodes,
                        &mut infix_frac,
                    )? {
                        ControlFlow::SkipToken => continue,
                        ControlFlow::ProcessToken => {}
                    }
                }
                // Parse the token.
                self.parse_token(cur_tokloc, ParseAs::Sequence, prev_class)?
            };
            prev_class = class;

            // Check if there are any superscripts or subscripts following the parsed node.
            let bounds = self.get_bounds(None)?.ensure_no_explicit_limits()?;

            match target {
                Node::Multiscripts {
                    base,
                    pre,
                    post: [],
                } if !bounds.is_trivial() => {
                    let post = self.arena.alloc_multiscript_pairs(&[bounds.into()]);
                    let node = self.commit(Node::Multiscripts { base, pre, post });
                    nodes.push(node);
                }
                _ => {
                    let node = match bounds.try_wrap_node_subsup(target) {
                        Some(node) => self.arena.push(node),
                        None => target,
                    };

                    nodes.push(node)
                }
            }
        }
        if let Some((numerator, with_line, delim)) = infix_frac {
            let denominator = mem::replace(&mut nodes, Vec::with_capacity(1));
            let frac = self.infix_frac_node(&numerator, &denominator, with_line, delim);
            nodes.push(frac);
        }
        if !keep_end_token {
            // Discard the end token.
            self.next_token()?;
        }
        self.state.transform = old_tf;
        self.state.style = old_style;
        Ok(nodes)
    }

    /// Parse the content of a table-like environment (the parser state must already have been
    /// set up for the environment) into its rows and cells.
    ///
    /// The rows are separated by `\\` and the cells within a row by `&`. The `\end{...}` token
    /// that ends the environment is not consumed. Rows may have different numbers of cells.
    ///
    /// With `numbered`, the rows are the rows of the equation, which carry the equation numbers.
    fn parse_table_rows(
        &mut self,
        env_span: Span,
        numbered: bool,
    ) -> ParseResult<(&'arena [TableRow<'arena>], Env, Span)> {
        self.with_depth(env_span, |this| {
            this.parse_table_rows_inner(env_span, numbered)
        })
    }

    fn parse_table_rows_inner(
        &mut self,
        env_span: Span,
        numbered: bool,
    ) -> ParseResult<(&'arena [TableRow<'arena>], Env, Span)> {
        let mut rows: Vec<TableRow<'arena>> = Vec::new();
        let mut cells: Vec<TableCell<'arena>> = Vec::new();
        // Loop over the rows of the table, until we reach a `\end{...}` or the end of input.
        let end_token = loop {
            // A `\hline`/`\hdashline` at the start of a row (whitespace is skipped by `peek`)
            // becomes the top border of that row.
            let border_top = if self.state.env.allow_hlines
                && let Token::HLine(line_type) = *self.tokens.peek().token()
            {
                self.tokens.next()?; // Consume the token.
                Some(line_type)
            } else {
                None
            };
            // `\shoveleft` or `\shoveright` at the start of a row becomes the "shove" of that row.
            let shove = if self.state.env.allow_shove
                && let Token::Shove(shove) = *self.tokens.peek().token()
            {
                self.tokens.next()?; // Consume the token.
                Some(shove)
            } else {
                None
            };

            // Loop over the cells of the row, until we reach a `\\`, `\end{...}` or the end of input.
            let end_token: Option<(Env, Span)> = 'cells: loop {
                // A cell behaves like its own formula (i.e., begins with Open), except for the
                // left-aligned columns (the 2nd, 4th, ...) of `align`-like environments: amsmath
                // starts those with an empty atom (`{}`), so the spacing is computed as if the cell
                // were preceded by a closing delimiter.
                let prev_class = if self.state.env.alternating_columns && cells.len() % 2 == 1 {
                    Class::Close
                } else {
                    Class::Open
                };
                let cell = self.parse_sequence(SequenceEnd::TableCell, prev_class, true)?;
                let cell = semantic::enrich(self.arena, &cell);
                cells.push(self.arena.push_slice(&cell));
                // We don't know *why* the sequence ended, so we have to look at the next token to
                // find out.
                let (token, span) = self.next_token()?.into_parts();
                match token {
                    Token::NewColumn => {}
                    Token::NewLine => {
                        break 'cells None;
                    }
                    Token::End(env) => break 'cells Some((env, span)),
                    _ => {
                        // There should be no other way to end a cell.
                        return Err(Box::new(LatexError(span.into(), LatexErrKind::Internal)));
                    }
                }
            };

            // In some environments, a `\\` right before `\end{...}` doesn't start a new row, so
            // we drop the empty row that follows it. An `\hline` in that row is a line below the
            // previous row instead.
            if let Some(end_token) = end_token
                && self.state.env.ignore_trailing_newline
                && shove.is_none()
                && matches!(cells.as_slice(), [cell] if cell.is_empty())
                && let Some(prev_row) = rows.last_mut()
            {
                prev_row.border_bottom = border_top;
                break end_token;
            }

            let label_info = if numbered {
                self.finish_numbered_row(end_token.is_some(), env_span)?
            } else {
                None
            };
            rows.push(TableRow {
                label_info,
                border_top,
                border_bottom: None,
                shove,
                cells: self.arena.alloc_table_cells(&cells),
            });
            cells.clear();

            if let Some(end_token) = end_token {
                break end_token;
            }
        };
        Ok((self.arena.alloc_table_rows(&rows), end_token.0, end_token.1))
    }

    /// Determine the equation number and link target of the row of the equation that has just
    /// ended. Without a display environment, the equation as a whole is its only row.
    fn finish_numbered_row(
        &mut self,
        is_last_row: bool,
        env_span: Span,
    ) -> ParseResult<Option<RowLabelInfo<'arena>>> {
        let Some(numbering) = &mut self.state.numbering else {
            return Ok(None);
        };
        let equation_counter = &mut self.tokens.stores.global_state.equation_count;
        let label_info = numbering
            .finish_row(equation_counter, is_last_row, self.arena)
            .map_err(|()| LatexError(env_span.into(), LatexErrKind::HardLimitExceeded))?;
        if let Some(RowLabelInfo {
            tag,
            link_target: Some(label),
        }) = label_info
        {
            self.tokens
                .stores
                .global_state
                .label_map
                .insert(KString::from_ref(label), KString::from_ref(tag.text));
        }
        Ok(label_info)
    }

    /// Build the fraction for an infix command like `\over` or `\choose`.
    fn infix_frac_node(
        &self,
        numerator: &[&'arena Node<'arena>],
        denominator: &[&'arena Node<'arena>],
        with_line: bool,
        delim: Option<InfixDelim>,
    ) -> &'arena Node<'arena> {
        let (lt_value, lt_unit) = if with_line {
            Length::none().into_parts()
        } else {
            Length::zero().into_parts()
        };
        let frac = self.commit(Node::Frac {
            num: semantic::enrich_to_node(self.arena, numerator, false),
            denom: semantic::enrich_to_node(self.arena, denominator, false),
            lt_value,
            lt_unit,
            attr: None,
        });
        if let Some(delim) = delim {
            let (open, close) = match delim {
                InfixDelim::Paren => (OPEN_PAREN, CLOSE_PAREN),
                InfixDelim::Brace => (OPEN_BRACE, CLOSE_BRACE),
                InfixDelim::Brack => (OPEN_BRACKET, CLOSE_BRACKET),
            };
            self.commit(fenced(
                self.arena,
                vec![frac],
                FenceOptions {
                    open: Some(open),
                    close: Some(close),
                    ..FenceOptions::default()
                },
            ))
        } else {
            frac
        }
    }

    #[inline]
    fn handle_tokens_without_output(
        &mut self,
        tokspan: &TokSpan,
        sequence_end: SequenceEnd,
        collected_nodes: &mut Vec<&'arena Node<'arena>>,
        infix_frac: &mut Option<(Vec<&'arena Node<'arena>>, bool, Option<InfixDelim>)>,
    ) -> ParseResult<ControlFlow> {
        let span = tokspan.span().into();
        let result: Result<(), LatexError> = match *tokspan.token() {
            Token::Eoi => {
                if let Some(end_token) = sequence_end.end_token() {
                    // The input has ended without the closing token.
                    Err(LatexError(span, LatexErrKind::UnclosedGroup(end_token)))
                } else {
                    return Ok(ControlFlow::ProcessToken);
                }
            }
            Token::InfixGenFrac { with_line, delim } => {
                // What follows is the denominator of a fraction, so it is not at the start of
                // the equation anymore, even if the numerator is empty.
                self.state.display_env.pass_start();
                if infix_frac.is_none() {
                    *infix_frac = Some((mem::take(collected_nodes), with_line, delim));
                    // The numerator was already parsed in the surrounding style (we only
                    // learn it's a fraction here), but we can at least shrink the style
                    // for the denominator. `parse_sequence` restores the style on exit.
                    self.state.style = self.state.style.shrink();
                    Ok(())
                } else {
                    Err(LatexError(span, LatexErrKind::MoreThanOneInfixCmd))
                }
            }
            // In a sequence, `\relax` really does produce nothing at all. In an argument it
            // has to produce an empty group instead; see `parse_token`.
            Token::Relax => Ok(()),
            // Where `\\` is not meaningful (outside of tables, or in `equation`), LaTeX ignores it.
            // As with `\relax`, it produces nothing in a sequence and an empty group in an
            // argument.
            Token::NewLine if !self.state.env.meaningful_newlines => Ok(()),
            Token::TransformSwitch(tf) => {
                // A display environment is not something that a switch can apply to.
                self.state.display_env.pass_start();
                self.state.transform = Some(tf);
                Ok(())
            }
            Token::NewCommand(mode) => {
                self.define_command(mode)?;
                Ok(())
            }
            Token::Let => {
                self.let_command(false)?;
                Ok(())
            }
            Token::Def(is_global) => {
                self.def_command(is_global)?;
                Ok(())
            }
            Token::Global => {
                self.global_prefix()?;
                Ok(())
            }
            Token::VerticalLineDef(def) => {
                self.state.vertical_line_def = def;
                Ok(())
            }
            Token::NoNumber => {
                if !self.state.env.forbid_tag
                    && let Some(numbering) = &mut self.state.numbering
                {
                    numbering.suppress_next_number = true;
                }
                Ok(())
            }
            Token::Tag => {
                let parenthesized = !self.next_star()?;
                // The argument of `\tag` is in text mode. For now, we only keep the text
                // itself and discard all style information.
                let snippets = self.extract_text(None, None, true)?;
                let mut builder = self.buffer.get_builder();
                for TextSnippet(_style, _size, _voffset, text, _href) in snippets {
                    builder.push_str(text);
                }
                let tag_name = builder.finish(self.arena);
                let misplaced = |correct_place| LatexErrKind::CannotBeUsedHere {
                    got: LimitedUsabilityToken::Tag,
                    correct_place,
                };
                match &mut self.state.numbering {
                    None => Err(LatexError(span, misplaced(Place::BlockEquation))),
                    Some(_) if self.state.env.forbid_tag => {
                        Err(LatexError(span, misplaced(Place::OutsideAligned)))
                    }
                    Some(numbering) if numbering.custom_next_tag.is_some() => {
                        Err(LatexError(span, LatexErrKind::MoreThanOneTag))
                    }
                    Some(numbering) => {
                        numbering.custom_next_tag = Some(EquationTag {
                            text: tag_name,
                            parenthesized,
                        });
                        // The tag belongs to the equation which we are in, so a display
                        // environment cannot begin after it.
                        self.state.display_env.pass_start();
                        Ok(())
                    }
                }
            }
            Token::Label => {
                let (label_name, _) = self.parse_string_literal(false)?;
                match &mut self.state.numbering {
                    None => Err(LatexError(
                        span,
                        LatexErrKind::CannotBeUsedHere {
                            got: LimitedUsabilityToken::Label,
                            correct_place: Place::BlockEquation,
                        },
                    )),
                    Some(numbering) if numbering.label.is_some() => {
                        Err(LatexError(span, LatexErrKind::MoreThanOneLabel))
                    }
                    Some(numbering) => {
                        numbering.label = Some(label_name);
                        // As with `\tag`, a display environment cannot begin after this.
                        self.state.display_env.pass_start();
                        Ok(())
                    }
                }
            }
            _ => {
                return Ok(ControlFlow::ProcessToken);
            }
        };
        match result {
            Ok(()) => Ok(ControlFlow::SkipToken),
            Err(e) => Err(Box::new(e)),
        }
    }

    /// Put the node onto the heap in the arena and return a reference to it.
    ///
    /// The advantage over using `Box` is that we can store the nodes in a contiguous
    /// memory block, and release all of them at once when the arena is dropped.
    ///
    /// Ideally, the node is constructed directly on the heap, so try to avoid
    /// constructing it on the stack and then moving it.
    fn commit(&self, node: Node<'arena>) -> &'arena Node<'arena> {
        self.arena.push(node)
    }

    /// Parse the given token into a node.
    ///
    /// A token which expands to other tokens is not a node of its own, so we go around again
    /// with the first token of the expansion. This is a loop rather than a tail call, because
    /// one expansion can lead to the next without limit.
    fn parse_token(
        &mut self,
        cur_tokloc: ParseResult<TokSpan>,
        parse_as: ParseAs,
        prev_class: Class,
    ) -> ParseResult<(Class, &'arena Node<'arena>)> {
        // If there is no token to parse, then report why, even if we are at the depth limit.
        let cur_tokloc = cur_tokloc?;
        self.with_depth(cur_tokloc.span(), |this| {
            this.parse_token_inner(cur_tokloc, parse_as, prev_class)
        })
    }

    fn parse_token_inner(
        &mut self,
        mut cur_tokloc: TokSpan,
        parse_as: ParseAs,
        prev_class: Class,
    ) -> ParseResult<(Class, &'arena Node<'arena>)> {
        // Whatever this token is, the start of the equation lies behind us once we are done
        // with it, and already while we parse what it contains. The permission which held up
        // to here is thus only valid for this token itself, or for the first token of its
        // expansion, which takes its place.
        let display_env = self.state.display_env.pass_start();
        loop {
            match self.parse_one_token(cur_tokloc, parse_as, prev_class, display_env)? {
                Parsed::Node(class, node) => return Ok((class, node)),
                Parsed::Expansion => cur_tokloc = self.next_token()?,
            }
        }
    }

    /// Wrap the node in the given scripts, if there are any.
    fn wrap_in_scripts(
        &self,
        node: &'arena Node<'arena>,
        scripts: Bounds<'arena>,
    ) -> &'arena Node<'arena> {
        match scripts.try_wrap_node_subsup(node) {
            Some(scripted) => self.commit(scripted),
            None => node,
        }
    }

    /// Parse one token into a node, or into the first token of its expansion.
    fn parse_one_token(
        &mut self,
        cur_tokloc: TokSpan,
        parse_as: ParseAs,
        prev_class: Class,
        display_env: DisplayEnvPermission,
    ) -> ParseResult<Parsed<'arena>> {
        let (cur_token, span) = cur_tokloc.into_parts();
        let mut class = Class::default();
        let node: Result<Node, LatexError> = match cur_token {
            Token::Digit(number) => 'digit: {
                if let Some(tf) = self.state.transform.and_then(MathVariant::text_transform) {
                    break 'digit Ok(Node::IdentifierChar(
                        tf.transform(number.into(), false),
                        LetterAttr::Default,
                    ));
                }
                let mut builder = self.buffer.get_builder();
                builder.push_char(number);
                if matches!(parse_as, ParseAs::Sequence) {
                    // Consume tokens as long as they are `Token::Number` or
                    // `Token::Letter('.')`,
                    // but the latter only if the token *after that* is a digit.
                    loop {
                        let ch = if let Token::Digit(number) = *self.tokens.peek().token() {
                            number
                        } else {
                            let ch = if matches!(self.tokens.peek().token(), &FULL_STOP_TOKEN) {
                                Some('.')
                            } else {
                                None
                            };
                            if let Some(ch) = ch {
                                if matches!(self.tokens.peek_second()?.token(), Token::Digit(_)) {
                                    ch
                                } else {
                                    break;
                                }
                            } else {
                                break;
                            }
                        };
                        builder.push_char(ch);
                        self.tokens.next()?;
                    }
                }
                Ok(Node::Number(builder.finish(self.arena)))
            }
            tok @ (Token::Letter(_, _) | Token::UprightLetter(_, _) | Token::Symbol(_, _)) => {
                let c: SuperChar = match tok {
                    Token::Letter(c, _) | Token::UprightLetter(c, _) => c.into(),
                    Token::Symbol(c, _) => c,
                    _ => unreachable!(),
                };
                let mut is_upright = matches!(tok, Token::UprightLetter(_, _));
                let mut with_tf = false;
                // Symbols like `\alpha` are only affected by some variants.
                let variant = self.state.transform.filter(|variant| {
                    !matches!(tok, Token::Symbol(_, _)) || variant.applies_to_all_symbols()
                });
                let ch = if let Some(variant) = variant {
                    match variant.text_transform() {
                        Some(tf) => {
                            with_tf = true;
                            tf.transform(c, is_upright)
                        }
                        None => {
                            is_upright = true;
                            c
                        }
                    }
                } else {
                    c
                };

                Ok(Node::IdentifierChar(
                    ch,
                    if is_upright && !with_tf {
                        LetterAttr::ForcedUpright
                    } else {
                        LetterAttr::Default
                    },
                ))
            }
            Token::Operator(operator) => {
                // The scripts come before the look-ahead (see `parse_token_and_scripts`).
                let (next_class, scripts) = self.get_next_class(parse_as)?;
                let (new_class, node) =
                    self.handle_operator(operator, parse_as, prev_class, next_class)?;
                let node = self.wrap_in_scripts(node, scripts);
                return Ok(Parsed::Node(new_class, node));
            }
            Token::OperatorWithLimits(op) => {
                class = Class::Operator;
                let has_movable_limits = matches!(op.category(), OpCategory::J);
                let has_bounds = !matches!(op.category(), OpCategory::C);

                let bounds_limits = if has_bounds {
                    self.get_bounds(None)?
                } else {
                    BoundsWithLimits::default()
                };

                let bounds = bounds_limits.bounds;

                let (left, right) = self.mathop_spacing(parse_as, prev_class, false)?;

                let (use_underover, attrs) = match (bounds_limits.limits(), has_movable_limits) {
                    (_, _) if bounds.is_trivial() => (false, OpAttrs::empty()),
                    (None, has_movable_limits)
                    | (Some(LimitsKind::Display), has_movable_limits @ true) => {
                        (has_movable_limits, OpAttrs::empty())
                    }
                    (Some(LimitsKind::Display), false) => (true, OpAttrs::FORCE_MOVABLE_LIMITS),
                    (Some(LimitsKind::Always), false) => (true, OpAttrs::empty()),
                    (Some(LimitsKind::Always), true) => (true, OpAttrs::NO_MOVABLE_LIMITS),
                    (Some(LimitsKind::Never), _) => (false, OpAttrs::empty()),
                };

                let target = self.commit(Node::Operator {
                    op: op.as_op(),
                    attrs,
                    roles: match op.category() {
                        OpCategory::C => OpRoles::ROLE_INFIX,
                        OpCategory::H | OpCategory::J => OpRoles::ROLE_PREFIX,
                        OpCategory::CJ => OpRoles::ROLE_INFIX | OpRoles::ROLE_PREFIX,
                    },
                    left,
                    right,
                    size: None,
                });

                if use_underover {
                    match bounds.try_wrap_node_underover(target) {
                        Some(node) => Ok(node),
                        None => return Ok(Parsed::Node(class, target)),
                    }
                } else {
                    match bounds.try_wrap_node_subsup(target) {
                        Some(node) => Ok(node),
                        None => return Ok(Parsed::Node(class, target)),
                    }
                }
            }
            Token::ForceOperatorWithLimits(op, large) => {
                class = Class::Operator;

                let bounds_with_limits = self.get_bounds(None)?;
                let bounds = bounds_with_limits.bounds;
                let (left, right) = self.mathop_spacing(parse_as, prev_class, true)?;
                // Only a large operator is grown and centred on the math axis; the limits
                // are placed the same way either way.
                let large_attrs = if large {
                    OpAttrs::SYMMETRIC_TRUE | OpAttrs::LARGEOP_TRUE
                } else {
                    OpAttrs::empty()
                };
                let (use_underover, attrs) = match bounds_with_limits.limits() {
                    _ if bounds.is_trivial() => (true, large_attrs),
                    None | Some(LimitsKind::Display) => {
                        (true, large_attrs | OpAttrs::FORCE_MOVABLE_LIMITS)
                    }
                    Some(LimitsKind::Always) => (true, large_attrs),
                    Some(LimitsKind::Never) => (false, large_attrs),
                };

                let target = self.commit(Node::Operator {
                    op,
                    attrs,
                    roles: OpRoles::ROLE_PREFIX | OpRoles::ROLE_INFIX | OpRoles::ROLE_POSTFIX,
                    left,
                    right,
                    size: None,
                });
                if use_underover {
                    if let Some(node) = bounds.try_wrap_node_underover(target) {
                        Ok(node)
                    } else {
                        return Ok(Parsed::Node(class, target));
                    }
                } else if let Some(node) = bounds.try_wrap_node_subsup(target) {
                    Ok(node)
                } else {
                    return Ok(Parsed::Node(class, target));
                }
            }
            Token::MathClass(kind) => {
                let tok_span = self.next_token()?;
                let (_, node) = self.parse_token(Ok(tok_span), ParseAs::Arg, prev_class)?;
                let (next_class, scripts) = self.get_next_class(parse_as)?;
                let (left, right) = match kind {
                    MathClassKind::Ord => {
                        class = Class::Default;
                        (Some(MathSpacing::Zero), Some(MathSpacing::Zero))
                    }
                    MathClassKind::Op => {
                        class = Class::Operator;
                        self.mathop_spacing(parse_as, prev_class, true)?
                    }
                    MathClassKind::Bin => {
                        class = Class::BinaryOp;
                        let spacing = self.state.bin_op_spacing(
                            parse_as.requires_spacing(),
                            prev_class,
                            next_class,
                            true,
                        );
                        (spacing, spacing)
                    }
                    MathClassKind::Rel => {
                        class = Class::Relation;
                        self.state.relation_spacing(prev_class, next_class, true)
                    }
                    MathClassKind::Open => {
                        class = Class::Open;
                        (Some(MathSpacing::Zero), Some(MathSpacing::Zero))
                    }
                    MathClassKind::Close => {
                        class = Class::Close;
                        (Some(MathSpacing::Zero), Some(MathSpacing::Zero))
                    }
                    MathClassKind::Punct => {
                        class = Class::Punctuation;
                        self.state.punctuation_spacing(next_class, true)
                    }
                    MathClassKind::Inner => {
                        class = Class::Inner;
                        self.state.mathinner_spacing(prev_class, next_class, true)
                    }
                };
                let spaced = match *node {
                    Node::Operator {
                        op,
                        attrs,
                        roles,
                        size,
                        left: _,
                        right: _,
                    } => Node::Operator {
                        op,
                        attrs: attrs | OpAttrs::STRETCHY_FALSE,
                        roles,
                        left,
                        right,
                        size,
                    },
                    Node::Row {
                        nodes: [],
                        attrs:
                            RowAttrs {
                                color: None,
                                style: None,
                                math_shift_compact: false,
                            },
                    } => Node::Operator {
                        // An empty `<mo></mo>` produces no spacing in Firefox
                        op: const { symbol::INVISIBLE_SEPARATOR.as_op() },
                        attrs: OpAttrs::empty(),
                        roles: OpRoles::empty(),
                        left,
                        right,
                        size: None,
                    },
                    _ if !scripts.is_trivial()
                        && (left != Some(MathSpacing::Zero)
                            || right != Some(MathSpacing::Zero)) =>
                    {
                        // Class spacing belongs outside the base and its scripts.
                        let scripted = self.wrap_in_scripts(node, scripts);
                        return Ok(Parsed::Node(
                            class,
                            self.commit(Node::Padded {
                                node: scripted,
                                width_0: false,
                                height_0: false,
                                left,
                                right,
                                voffset: None,
                            }),
                        ));
                    }
                    _ => Node::Padded {
                        node,
                        width_0: false,
                        height_0: false,
                        left,
                        right,
                        voffset: None,
                    },
                };
                let target = self.commit(spaced);
                return Ok(Parsed::Node(class, self.wrap_in_scripts(target, scripts)));
            }
            Token::Enclose(notation) => {
                let content = self.parse_next(ParseAs::ArgWithSpace)?;
                Ok(Node::Enclose { content, notation })
            }
            Token::Space(space) => {
                // Spaces pass through the symbol class.
                class = prev_class;
                Ok(Node::Space(space))
            }
            Token::CustomSpace(kind) => {
                let (length, span) = self.parse_string_literal(false)?;
                let trimmed = length.trim_ascii();
                match parse_length_specification(trimmed) {
                    Some((space, unit, is_math_unit)) => {
                        let math_unit_expected = matches!(kind, UnitKind::MathUnits);
                        if is_math_unit == math_unit_expected {
                            Ok(Node::Space(space))
                        } else {
                            Err(LatexError(
                                span,
                                LatexErrKind::IllegalUnit {
                                    unit: KString::from_ref(unit),
                                    math_unit_expected,
                                },
                            ))
                        }
                    }
                    None => Err(LatexError(
                        span,
                        LatexErrKind::ExpectedLength(KString::from_ref(length)),
                    )),
                }
            }
            Token::KernOrSkip(kind) => {
                // Spaces pass through the symbol class.
                class = prev_class;
                Ok(self.parse_kern_or_skip(kind, span.end())?)
            }
            Token::NonBreakingSpace => Ok(Node::Text {
                text_style: None,
                text_size: None,
                text: "\u{A0}",
            }),
            Token::Sqrt => {
                let next = self.next_token();
                if let Ok(tokloc) = &next
                    && matches!(tokloc.token(), Token::SquareBracketOpen)
                {
                    // FIXME: We should perhaps use set `right_boundary_hack` here.
                    // The index of `<mroot>` is two script levels smaller than the base.
                    let degree_style = self.state.style.scriptify().scriptify();
                    let old_style = mem::replace(&mut self.state.style, degree_style);
                    let degree = self.parse_nested_sequence(
                        EndToken::SquareBracketClose,
                        Class::Open,
                        false,
                    )?;
                    self.state.style = old_style;
                    let content = self.parse_next(ParseAs::Arg)?;
                    Ok(Node::Root(
                        semantic::enrich_to_node(self.arena, &degree, true),
                        content,
                    ))
                } else {
                    Ok(Node::Sqrt(
                        self.parse_token(next, ParseAs::Arg, Class::Default)?.1,
                    ))
                }
            }
            Token::Frac(attr) | Token::Binom(attr) => {
                let inner_style = match attr {
                    None => self.state.style.shrink(),
                    Some(FracAttr::CFracStyle | FracAttr::DisplayStyleTrue) => Style::Text,
                    Some(FracAttr::DisplayStyleFalse) => Style::Script,
                };
                let old_style = mem::replace(&mut self.state.style, inner_style);
                let num = self.parse_next(ParseAs::Arg)?;
                let denom = self.parse_next(ParseAs::Arg)?;
                self.state.style = old_style;
                if matches!(cur_token, Token::Binom(_)) {
                    let (lt_value, lt_unit) = Length::zero().into_parts();
                    Ok(fenced(
                        self.arena,
                        vec![self.commit(Node::Frac {
                            num,
                            denom,
                            lt_value,
                            lt_unit,
                            attr,
                        })],
                        FenceOptions {
                            open: Some(OPEN_PAREN),
                            close: Some(CLOSE_PAREN),
                            ..FenceOptions::default()
                        },
                    ))
                } else {
                    let (lt_value, lt_unit) = Length::none().into_parts();
                    Ok(Node::Frac {
                        num,
                        denom,
                        lt_value,
                        lt_unit,
                        attr,
                    })
                }
            }
            Token::Genfrac => 'genfrac: {
                fn get_delimiter(
                    parser: &mut Parser<'_, '_>,
                ) -> Result<Option<StretchableOp>, Box<LatexError>> {
                    let tok = parser.tokens.read_argument(false)?.into_one_or_none()?;
                    Ok(match tok {
                        OneOrNone::One(tok) => {
                            Some(extract_delimiter(tok, DelimiterModifier::Genfrac)?)
                        }
                        OneOrNone::None(_) => None,
                    })
                }
                let open = get_delimiter(self)?;
                let close = get_delimiter(self)?;
                let (length, span) = self.parse_string_literal(false)?;
                let lt = match length.trim_ascii() {
                    "" => Length::none(),
                    decimal => {
                        parse_length_specification(decimal)
                            .ok_or_else(|| {
                                Box::new(LatexError(
                                    span,
                                    LatexErrKind::ExpectedLength(KString::from_ref(decimal)),
                                ))
                            })?
                            .0
                    }
                };
                let style_token: Option<TokSpan> =
                    self.tokens.read_argument(false)?.into_one_or_none()?.into();
                let style = if let Some(tokspan) = style_token {
                    if let Token::Digit(num) = tokspan.token() {
                        match num {
                            '0' => Some(Style::Display),
                            '1' => Some(Style::Text),
                            '2' => Some(Style::Script),
                            '3' => Some(Style::ScriptScript),
                            _ => {
                                break 'genfrac Err(LatexError(
                                    tokspan.span().into(),
                                    LatexErrKind::ExpectedArgumentGotEOI,
                                ));
                            }
                        }
                    } else {
                        break 'genfrac Err(LatexError(
                            tokspan.span().into(),
                            LatexErrKind::ExpectedArgumentGotEOI,
                        ));
                    }
                } else {
                    None
                };
                let inner_style = style.unwrap_or(self.state.style).shrink();
                let old_style = mem::replace(&mut self.state.style, inner_style);
                let num = self.parse_next(ParseAs::Arg)?;
                let denom = self.parse_next(ParseAs::Arg)?;
                self.state.style = old_style;
                let attr = None;
                let (lt_value, lt_unit) = lt.into_parts();
                Ok(fenced(
                    self.arena,
                    vec![self.commit(Node::Frac {
                        num,
                        denom,
                        lt_value,
                        lt_unit,
                        attr,
                    })],
                    FenceOptions {
                        open,
                        close,
                        style,
                        ..FenceOptions::default()
                    },
                ))
            }
            Token::Accent(op, is_over, attr) => {
                let target = self.parse_next(ParseAs::ArgWithSpace)?;
                if is_over {
                    Ok(Node::OverAccent(op.as_op(), attr, target))
                } else {
                    Ok(Node::UnderAccent(op.as_op(), attr, target))
                }
            }
            Token::Overset | Token::Underset => {
                let old_style = mem::replace(&mut self.state.style, Style::Script);
                let symbol = self.parse_next(ParseAs::Arg)?;
                self.state.style = old_style;
                let token = self.next_token()?;
                let old_boundary_hack = mem::replace(&mut self.state.right_boundary_hack, true);
                // The target's spacing is determined as if it were in the sequence, so its
                // scripts are parsed along with it; they go onto the whole construct below.
                let (new_class, target, scripts) = if let Token::Operator(operator) = token.token()
                {
                    let (next_class, scripts) = self.get_next_class(parse_as)?;
                    let (new_class, node) = self.handle_operator(
                        *operator,
                        ParseAs::ContinueSequence,
                        prev_class,
                        next_class,
                    )?;
                    (new_class, node, scripts)
                } else {
                    // As an argument, the whole construct has no neighbors, so neither does
                    // the target.
                    let target_parse_as = if parse_as.in_sequence() {
                        ParseAs::ContinueSequence
                    } else {
                        parse_as
                    };
                    let (new_class, target) =
                        self.parse_token(Ok(token), target_parse_as, prev_class)?;
                    (new_class, target, Bounds::default())
                };
                self.state.right_boundary_hack = old_boundary_hack;
                class = new_class;
                let node = self.commit(if matches!(cur_token, Token::Overset) {
                    Node::Over { symbol, target }
                } else {
                    Node::Under { symbol, target }
                });
                return Ok(Parsed::Node(class, self.wrap_in_scripts(node, scripts)));
            }
            Token::OverUnderBrace(x, is_over) => {
                let target = self.parse_next(ParseAs::ArgWithSpace)?;
                let base = if is_over {
                    Node::OverAccent(x.as_op(), OpAttrs::empty(), target)
                } else {
                    Node::UnderAccent(x.as_op(), OpAttrs::empty(), target)
                };
                if (is_over && matches!(self.tokens.peek().token(), Token::Superscript))
                    || (!is_over && matches!(self.tokens.peek().token(), Token::Subscript))
                {
                    let target = self.commit(base);
                    self.next_token()?; // Discard the circumflex or underscore token.
                    let label_style = self.state.style.scriptify();
                    let old_style = mem::replace(&mut self.state.style, label_style);
                    let expl = self.parse_next(ParseAs::Arg)?;
                    self.state.style = old_style;
                    if is_over {
                        Ok(Node::Over {
                            symbol: expl,
                            target,
                        })
                    } else {
                        Ok(Node::Under {
                            symbol: expl,
                            target,
                        })
                    }
                } else {
                    Ok(base)
                }
            }
            ref tok @ (Token::PseudoOperator(name) | Token::PseudoOperatorLimits(name)) => {
                class = Class::Operator;
                let bounds_limits = self.get_bounds(None)?;
                let bounds = bounds_limits.bounds;

                let limits_by_default = matches!(tok, Token::PseudoOperatorLimits(_));
                let use_underover = self.pseudo_op_uses_underover(
                    bounds,
                    bounds_limits.limits(),
                    limits_by_default,
                );

                // Compute spacing after getting the bounds, so that we don't
                // consider tokens that are part of the bounds for spacing calculations.
                let target = if parse_as.in_sequence() {
                    let (left, right) = self.mathop_spacing(parse_as, prev_class, true)?;
                    self.commit(Node::PseudoOp { left, right, name })
                } else {
                    // A lone argument has no neighbors to be spaced from and nothing that
                    // it could be applied to, so it is just the name of the operator.
                    self.commit(semantic::operator_name_identifier(name))
                };

                if use_underover {
                    match bounds.try_wrap_node_underover(target) {
                        Some(node) => Ok(node),
                        None => return Ok(Parsed::Node(class, target)),
                    }
                } else {
                    match bounds.try_wrap_node_subsup(target) {
                        Some(node) => Ok(node),
                        None => return Ok(Parsed::Node(class, target)),
                    }
                }
            }
            Token::Overlay(overlay) => {
                // `\not` has to be followed by something:

                let tok_span = self.next_token()?;
                let new_span = tok_span.span();
                // Operators need to know the next class for spacing, so we retrieve that here.
                // This also means we have to handle the sub-/superscripts later.
                let (new_class, node, scripts) = if let Token::Operator(operator) = tok_span.token()
                {
                    let (next_class, scripts) = self.get_next_class(parse_as)?;
                    let (new_class, node) = self.handle_operator(
                        *operator,
                        ParseAs::ContinueSequence,
                        prev_class,
                        next_class,
                    )?;
                    (new_class, node, scripts)
                } else {
                    // As an argument, the whole construct has no neighbors, so neither does
                    // the target.
                    let target_parse_as = if parse_as.in_sequence() {
                        ParseAs::ContinueSequence
                    } else {
                        parse_as
                    };
                    let (new_class, target) =
                        self.parse_token(Ok(tok_span), target_parse_as, prev_class)?;
                    (new_class, target, Bounds::default())
                };
                class = new_class;

                /// Helper for `Node::PseudoOp` and `Node::IdentifierStr` below.
                /// Finds the byte offset of the location immediately after the
                /// first character in the string, and if the character is followed
                /// by a variation selector, then after that as well.
                ///
                /// (We don't want to insert an overlay between a base char and its variation selector)
                fn after_first_char_and_vs(s: &str) -> usize {
                    let mut indices = s.char_indices();
                    if indices.next().is_none() {
                        // empty string
                        return 0;
                    }

                    let Some((after_first_char_idx, snd_char)) = indices.next() else {
                        // string is 1 char long
                        return s.len();
                    };

                    if matches!(snd_char, '\u{FE00}'..'\u{FE0F}') {
                        // There's a variation selector (3 bytes in utf8)
                        after_first_char_idx + 3
                    } else {
                        // No variation selector
                        after_first_char_idx
                    }
                }

                let overlaid = match *node {
                    Node::Operator {
                        op,
                        attrs,
                        roles,
                        size,
                        left,
                        right,
                    } => Ok(Node::Operator {
                        op: op.with_overlay(overlay),
                        attrs,
                        roles,
                        size,
                        left,
                        right,
                    }),

                    Node::IdentifierChar(ident, letter_attr) => Ok(Node::IdentifierChar(
                        ident.with_overlay(overlay),
                        letter_attr,
                    )),

                    Node::PseudoOp { name, left, right } => {
                        let mut builder = self.buffer.get_builder();
                        let insert_idx = after_first_char_and_vs(name);
                        builder.push_str(&name[..insert_idx]);
                        builder.push_char(overlay.into());
                        builder.push_str(&name[insert_idx..]);
                        let name = builder.finish(self.arena);
                        Ok(Node::PseudoOp { name, left, right })
                    }

                    Node::IdentifierStr(str) => {
                        let mut builder = self.buffer.get_builder();
                        let insert_idx = after_first_char_and_vs(str);
                        builder.push_str(&str[..insert_idx]);
                        builder.push_char(overlay.into());
                        builder.push_str(&str[insert_idx..]);
                        let str = builder.finish(self.arena);
                        Ok(Node::IdentifierStr(str))
                    }

                    _ => Err(LatexError(new_span.into(), LatexErrKind::ExpectedRelation)),
                };
                if scripts.is_trivial() {
                    overlaid
                } else {
                    let target = self.commit(overlaid?);
                    return Ok(Parsed::Node(class, self.wrap_in_scripts(target, scripts)));
                }
            }
            Token::Transform(tf) => {
                let old_tf = self.state.transform.replace(tf);
                let mut content = self.parse_next(ParseAs::ArgWithSpace)?;
                self.state.transform = old_tf;
                if parse_as.in_sequence() {
                    // Rewrite the pseudo operator *now* before we see the arguments.
                    if let Some((identifier, _)) =
                        semantic::rewrite_pseudo_operator(content, self.arena)
                    {
                        content = identifier;
                    }
                }
                return Ok(Parsed::Node(Class::Close, content));
            }
            Token::TransformSwitch(_)
            | Token::NoNumber
            | Token::Tag
            | Token::Label
            | Token::NewCommand(_)
            | Token::Let
            | Token::Def(_)
            | Token::Global
            | Token::InfixGenFrac { .. } => Err(LatexError(
                span.into(),
                LatexErrKind::CannotBeUsedAsArgument,
            )),
            Token::GroupBegin => {
                let content = self.parse_nested_sequence(
                    EndToken::GroupClose,
                    if matches!(parse_as, ParseAs::ContinueSequence) {
                        prev_class
                    } else {
                        Class::Open
                    },
                    false,
                )?;
                let mut node = semantic::enrich_to_node(
                    self.arena,
                    &content,
                    matches!(parse_as, ParseAs::Arg),
                );
                if parse_as.in_sequence() {
                    // Rewrite the pseudo operator *now* before we see the arguments.
                    if let Some((identifier, _)) =
                        semantic::rewrite_pseudo_operator(node, self.arena)
                    {
                        node = identifier;
                    }
                }
                return Ok(Parsed::Node(Class::Default, node));
            }
            Token::SquareBracketOpen => {
                class = Class::Open;
                Ok(Node::Operator {
                    op: symbol::LEFT_SQUARE_BRACKET.as_op(),
                    attrs: OpAttrs::STRETCHY_FALSE,
                    roles: OpRoles::ROLE_OPEN,
                    left: None,
                    right: None,
                    size: None,
                })
            }
            Token::SquareBracketClose => Ok(Node::Operator {
                op: symbol::RIGHT_SQUARE_BRACKET.as_op(),
                attrs: OpAttrs::STRETCHY_FALSE,
                roles: OpRoles::ROLE_CLOSE,
                left: None,
                right: None,
                size: None,
            }),
            Token::Left => {
                let tok_loc = self.next_token()?;
                let open_paren = if matches!(tok_loc.token(), &FULL_STOP_TOKEN) {
                    None
                } else {
                    Some(extract_delimiter(tok_loc, DelimiterModifier::Left)?)
                };
                let content = self.parse_nested_sequence(EndToken::Right, Class::Open, false)?;
                let content = semantic::enrich(self.arena, &content);
                let tok_loc = self.next_token()?;
                let close_paren = if matches!(tok_loc.token(), &FULL_STOP_TOKEN) {
                    None
                } else {
                    Some(extract_delimiter(tok_loc, DelimiterModifier::Right)?)
                };
                // From the outside, `\left...\right` is a `mathinner` atom.
                class = Class::Inner;
                Ok(self.inner_fence(content, open_paren, close_paren, parse_as, prev_class)?)
            }
            Token::Middle => {
                class = Class::Open;
                let tok_loc = self.next_token()?;
                let op = extract_delimiter(tok_loc, DelimiterModifier::Middle)?;
                let spacing = if matches!(op.spacing, DelimiterSpacing::Zero) {
                    None
                } else {
                    Some(MathSpacing::Zero)
                };
                Ok(Node::Operator {
                    op: op.as_op(),
                    attrs: middle_stretch_attrs(op),
                    roles: OpRoles::empty(),
                    left: spacing,
                    right: spacing,
                    size: None,
                })
            }
            Token::Big(size, paren_type) => {
                let tok_loc = self.next_token()?;
                let paren = extract_delimiter(tok_loc, DelimiterModifier::Big)?;
                // `\big` commands without the "l" or "r" really produce `Class::Default`.
                class = match paren_type {
                    Some(ParenType::Left) => Class::Open,
                    Some(ParenType::Right) => Class::Close,
                    Some(ParenType::Middle) => Class::Relation,
                    None => Class::Default,
                };
                // Convert stretchy property to OpAttrs.
                let mut attrs = match paren.stretchy {
                    Stretchy::PrePostfix | Stretchy::Never => {
                        OpAttrs::STRETCHY_TRUE | OpAttrs::SYMMETRIC_TRUE
                    }
                    Stretchy::AlwaysAsymmetric => OpAttrs::SYMMETRIC_TRUE,
                    Stretchy::Always => OpAttrs::empty(),
                };
                // Semantic role from paren type
                let roles = match paren_type {
                    Some(ParenType::Left) => OpRoles::ROLE_OPEN,
                    Some(ParenType::Right) => OpRoles::ROLE_CLOSE,
                    Some(ParenType::Middle) | None => OpRoles::ROLE_INFIX,
                };
                // Determine form and spacing attributes based on paren_type
                // and delimiter spacing.
                let (left, right, scripts) = if matches!(paren_type, Some(ParenType::Middle)) {
                    let (next_class, scripts) = self.get_next_class(parse_as)?;
                    if matches!(paren.spacing, DelimiterSpacing::InfixRelation) {
                        attrs |= OpAttrs::FORM_INFIX;
                    }
                    let (left, right) = self.state.relation_spacing(
                        prev_class,
                        next_class,
                        !matches!(
                            paren.spacing,
                            DelimiterSpacing::InfixRelation | DelimiterSpacing::Relation
                        ),
                    );
                    (left, right, scripts)
                } else {
                    // We need to achieve open/close spacing here (i.e., zero spacing)
                    // If the delimiter has relation spacing only in infix positions, then we can
                    // get spacing to zero by setting the form attributes.
                    let (left, right) = if let Some(paren_type) = paren_type
                        && matches!(paren.spacing, DelimiterSpacing::InfixRelation)
                    {
                        // We already handled the spacing for middle delimiters above, so we only
                        // need to set the form attributes for left and right delimiters here.
                        if matches!(paren_type, ParenType::Left) {
                            attrs |= OpAttrs::FORM_PREFIX;
                        } else {
                            attrs |= OpAttrs::FORM_POSTFIX;
                        }
                        (None, None)
                    } else if matches!(
                        paren.spacing,
                        DelimiterSpacing::InfixRelation
                            | DelimiterSpacing::Relation
                            | DelimiterSpacing::Other
                    ) {
                        (Some(MathSpacing::Zero), Some(MathSpacing::Zero))
                    } else {
                        (None, None)
                    };
                    (left, right, Bounds::default())
                };
                let target = self.commit(Node::Operator {
                    op: paren.as_op(),
                    attrs,
                    roles,
                    size: Some(size),
                    left,
                    right,
                });
                return Ok(Parsed::Node(class, self.wrap_in_scripts(target, scripts)));
            }
            Token::Begin(env) => 'begin_env: {
                let spec = if matches!(env, Env::Array | Env::DArray | Env::Subarray) {
                    // Parse the array options.
                    let (options, span) = self.parse_string_literal(false)?;
                    let Some(mut spec) = parse_column_specification(options, self.arena) else {
                        break 'begin_env Err(LatexError(
                            span,
                            LatexErrKind::ExpectedColSpec(KString::from_ref(options)),
                        ));
                    };
                    if matches!(env, Env::Subarray) {
                        spec.is_sub = true;
                    }
                    Some(spec)
                } else {
                    None
                };

                let array_spec = spec.map(|spec| self.arena.alloc_array_spec(spec));

                // Like switch-like commands, an environment can only be used in a sequence.
                if !parse_as.in_sequence() {
                    break 'begin_env Err(LatexError(
                        span.into(),
                        LatexErrKind::CannotBeUsedAsArgument,
                    ));
                }

                // A display environment is a whole equation, so it can only be the first
                // thing in a block equation, which also rules out any kind of nesting.
                if env.is_display_env() {
                    let err_kind = match display_env {
                        DisplayEnvPermission::Allowed => None,
                        DisplayEnvPermission::NotAtStart => {
                            Some(LatexErrKind::DisplayEnvNotAtStart(env))
                        }
                        DisplayEnvPermission::InlineMath => {
                            Some(LatexErrKind::DisplayEnvInInlineMath(env))
                        }
                    };
                    if let Some(err_kind) = err_kind {
                        break 'begin_env Err(LatexError(span.into(), err_kind));
                    }
                    // From here on, it is the rows of the environment which are numbered.
                    let tags = self.tokens.stores.parser_cfg.tags;
                    self.state.numbering = Some(env.numbering(tags));
                }

                let mut env_state = env.new_state();
                env_state.forbid_tag |= self.state.env.forbid_tag;
                let old_style = mem::replace(&mut self.state.style, env.style());
                let old_env_state = mem::replace(&mut self.state.env, env_state);

                let (rows, end_env, end_span) =
                    self.parse_table_rows(span, env.is_display_env())?;

                self.state.style = old_style;
                self.state.env = old_env_state;

                // Verity that the \end{env} token matches the \begin{env}.
                if end_env != env {
                    break 'begin_env Err(LatexError(
                        end_span.into(),
                        LatexErrKind::MismatchedEnvironment {
                            expected: env,
                            got: end_env,
                        },
                    ));
                }

                // A display environment also has to be the last thing in the equation. It began
                // at the start of the top-level sequence, so only the end of the input may follow.
                if env.is_display_env() {
                    let next = self.tokens.peek();
                    if !matches!(next.token(), Token::Eoi) {
                        break 'begin_env Err(LatexError(
                            next.span().into(),
                            LatexErrKind::ContentAfterDisplayEnv(env),
                        ));
                    }
                    // The environment is the whole equation and has done the numbering, so
                    // the equation doesn't get a number of its own (see `number_top_level`).
                    self.state.numbering = None;
                }

                let node = env.construct_node(rows, array_spec);
                if let Some((open, close)) = env.delimiters() {
                    // Like `\left...\right`, this is a `mathinner` atom.
                    class = Class::Inner;
                    let content = vec![self.commit(node)];
                    Ok(self.inner_fence(content, open, close, parse_as, prev_class)?)
                } else if matches!(env, Env::SmallMatrix) {
                    // amsmath puts a `\,` on both sides of a `smallmatrix`. Unlike the
                    // content of the matrix, the spaces scale with the style outside of it.
                    class = Class::Close;
                    let thin_space = self.commit(Node::Space(LatexUnit::Mu.length_with_unit(3.0)));
                    let table = self.commit(node);
                    Ok(Node::Row {
                        nodes: self.arena.push_slice(&[thin_space, table, thin_space]),
                        attrs: RowAttrs::DEFAULT,
                    })
                } else {
                    class = Class::Close;
                    Ok(node)
                }
            }
            Token::OperatorName { with_limits } => {
                class = Class::Operator;
                let with_limits = with_limits || self.next_star()?;
                let snippets = self.extract_text(None, None, false)?;
                let mut builder = self.buffer.get_builder();
                for TextSnippet(_style, _size, _voffset, text, _href) in snippets {
                    builder.push_str(text);
                }
                let letters = builder.finish(self.arena);
                let bounds_limits = self.get_bounds(None)?;
                let bounds = bounds_limits.bounds;

                let use_underover =
                    self.pseudo_op_uses_underover(bounds, bounds_limits.limits(), with_limits);

                // Compute spacing after getting the bounds, so that we don't
                // consider tokens that are part of the bounds for spacing calculations.
                let op = if parse_as.in_sequence() {
                    let (left, right) = self.mathop_spacing(parse_as, prev_class, true)?;
                    self.commit(Node::PseudoOp {
                        left,
                        right,
                        name: letters,
                    })
                } else {
                    // See `Token::PseudoOperator` above.
                    self.commit(semantic::operator_name_identifier(letters))
                };

                if use_underover {
                    match bounds.try_wrap_node_underover(op) {
                        Some(node) => Ok(node),
                        None => return Ok(Parsed::Node(class, op)),
                    }
                } else {
                    match bounds.try_wrap_node_subsup(op) {
                        Some(node) => Ok(node),
                        None => return Ok(Parsed::Node(class, op)),
                    }
                }
            }
            Token::Text(transform) => {
                let snippets = self.extract_text(transform, None, true)?;
                let nodes = snippets
                    .into_iter()
                    .map(|snippet| self.text_snippet_to_node(snippet))
                    .collect::<Vec<_>>();
                return Ok(Parsed::Node(
                    Class::Close,
                    node_vec_to_node(self.arena, &nodes),
                ));
            }
            Token::RaiseBox => {
                let (initial_voffset_str, span) = self.parse_string_literal(false)?;
                let initial_voffset = match parse_length_specification(initial_voffset_str) {
                    Some((voffset, unit, is_math_unit)) => {
                        if is_math_unit {
                            return Err(Box::new(LatexError(
                                span,
                                LatexErrKind::IllegalUnit {
                                    unit: KString::from_ref(unit),
                                    math_unit_expected: false,
                                },
                            )));
                        }
                        LengthSet::from(voffset)
                    }
                    None => {
                        return Err(Box::new(LatexError(
                            span,
                            LatexErrKind::ExpectedLength(KString::from_ref(initial_voffset_str)),
                        )));
                    }
                };
                let snippets = self.extract_text(None, Some(initial_voffset), true)?;
                let nodes = snippets
                    .into_iter()
                    .map(|snippet| self.text_snippet_to_node(snippet))
                    .collect::<Vec<_>>();
                return Ok(Parsed::Node(
                    Class::Close,
                    semantic::enrich_to_node(self.arena, &nodes, false),
                ));
            }
            Token::NewColumn => {
                // At the top level of a table cell, `&` ends the cell (see `parse_table_rows`)
                // before it can reach this point, so here it is always misplaced: either in an
                // environment without columns, or in a group or an argument within a cell.
                let correct_place = if self.state.env.allow_columns {
                    Place::TableEnvTopLevel
                } else {
                    Place::TableEnv
                };
                Err(LatexError(
                    span.into(),
                    LatexErrKind::CannotBeUsedHere {
                        got: LimitedUsabilityToken::Ampersand,
                        correct_place,
                    },
                ))
            }
            tok @ (Token::HLine(_) | Token::Shove(_) | Token::Limits(_)) => {
                let (got, correct_place) = match tok {
                    Token::HLine(_) => (LimitedUsabilityToken::HLine, Place::ArrayRowStart),
                    Token::Shove(_) => (LimitedUsabilityToken::Shove, Place::MultlineRowStart),
                    Token::Limits(kind) => (kind.into(), Place::AfterBigOp),
                    _ => unreachable!(),
                };
                Err(LatexError(
                    span.into(),
                    LatexErrKind::CannotBeUsedHere { got, correct_place },
                ))
            }
            Token::NewLine => {
                if !self.state.env.meaningful_newlines {
                    // In a sequence, this is already skipped in `handle_tokens_without_output`,
                    // so we only get here in an argument.
                    Ok(Node::EMPTY_ROW)
                } else {
                    // At the top level of a table cell, `\\` ends the cell (see
                    // `parse_table_rows`) before it can reach this point, so here it is always
                    // misplaced: in a group or an argument within a cell.
                    Err(LatexError(
                        span.into(),
                        LatexErrKind::CannotBeUsedHere {
                            got: LimitedUsabilityToken::NewLine,
                            correct_place: Place::TableEnvTopLevel,
                        },
                    ))
                }
            }
            Token::EqRef => {
                let (label_name, _) = self.parse_string_literal(false)?;
                Ok(Node::EqRef(label_name))
            }
            Token::Cramped => {
                // Optional style argument in square brackets (e.g. `\cramped[\scriptstyle]{b}`),
                // handled in the same style as `\sqrt`'s optional degree argument.
                let next = self.next_token();
                let (style, inner) = if let Ok(tokloc) = &next
                    && matches!(tokloc.token(), Token::SquareBracketOpen)
                {
                    let style_tok = self.next_token()?;
                    let style = match *style_tok.token() {
                        Token::Style(style) => {
                            let closing_tok = self.next_token()?;
                            if *closing_tok.token() != Token::SquareBracketClose {
                                return Err(Box::new(LatexError(
                                    closing_tok.span().into(),
                                    LatexErrKind::ExpectedAtMostOneToken,
                                )));
                            }
                            Some(style)
                        }
                        Token::SquareBracketClose => None,
                        _ => {
                            return Err(Box::new(LatexError(
                                style_tok.span().into(),
                                LatexErrKind::ExpectedStyle,
                            )));
                        }
                    };

                    let inner = self.parse_next(ParseAs::Arg)?;
                    (style, inner)
                } else {
                    let inner = self.parse_token(next, ParseAs::Arg, prev_class)?.1;
                    (None, inner)
                };

                Ok(Node::Row {
                    nodes: self.arena.push_slice(&[inner]),
                    attrs: RowAttrs {
                        math_shift_compact: true,
                        style,
                        ..RowAttrs::DEFAULT
                    },
                })
            }
            Token::Color => 'color: {
                let color = if Token::SquareBracketOpen == *self.tokens.peek().token() {
                    let next = self.next_token()?;
                    debug_assert_eq!(&Token::SquareBracketOpen, next.token(),);
                    let mut type_name_builder = self.buffer.get_builder();
                    loop {
                        let next = self.tokens.next();
                        match next.as_ref().map(TokSpan::token) {
                            Ok(Token::Letter(c, _)) => {
                                type_name_builder.push_char(*c);
                            }
                            Ok(Token::SquareBracketClose) => break,
                            _ => {
                                break 'color Err(LatexError(
                                    span.into(),
                                    LatexErrKind::UnknownColor(KString::from_ref(
                                        type_name_builder.finish(self.arena),
                                    )),
                                ));
                            }
                        }
                    }
                    let type_name = type_name_builder.finish(self.arena);
                    let Ok((color_description, span)) = self.parse_string_literal(false) else {
                        break 'color Err(LatexError(
                            span.into(),
                            LatexErrKind::ExpectedArgumentGotEOI,
                        ));
                    };
                    match type_name {
                        "rgb" => {
                            let mut parts = split_on_ascii(color_description, b',');
                            let (Some(r), Some(g), Some(b)) =
                                (parts.next(), parts.next(), parts.next())
                            else {
                                break 'color Err(LatexError(
                                    span,
                                    LatexErrKind::UnknownColor(KString::from_ref(
                                        color_description,
                                    )),
                                ));
                            };
                            let (Some(r), Some(g), Some(b)) = (
                                limited_float_parse(r.trim()),
                                limited_float_parse(g.trim()),
                                limited_float_parse(b.trim()),
                            ) else {
                                break 'color Err(LatexError(
                                    span,
                                    LatexErrKind::UnknownColor(KString::from_ref(
                                        color_description,
                                    )),
                                ));
                            };
                            (
                                (r * 255.0 + 0.5) as u8,
                                (g * 255.0 + 0.5) as u8,
                                (b * 255.0 + 0.5) as u8,
                            )
                        }
                        "RGB" => {
                            let mut parts = split_on_ascii(color_description, b',');
                            let (Some(r), Some(g), Some(b)) =
                                (parts.next(), parts.next(), parts.next())
                            else {
                                break 'color Err(LatexError(
                                    span,
                                    LatexErrKind::UnknownColor(KString::from_ref(
                                        color_description,
                                    )),
                                ));
                            };
                            let (Some(r), Some(g), Some(b)) = (
                                limited_float_parse(r.trim()),
                                limited_float_parse(g.trim()),
                                limited_float_parse(b.trim()),
                            ) else {
                                break 'color Err(LatexError(
                                    span,
                                    LatexErrKind::UnknownColor(KString::from_ref(
                                        color_description,
                                    )),
                                ));
                            };
                            (r as u8, g as u8, b as u8)
                        }
                        "HTML" => {
                            fn hex(h: u8) -> u8 {
                                match h {
                                    b'0'..=b'9' => h - b'0',
                                    b'a'..=b'f' => h - b'a' + 10,
                                    b'A'..=b'F' => h - b'A' + 10,
                                    _ => 0,
                                }
                            }
                            match color_description.as_bytes() {
                                &[r1, r2, g1, g2, b1, b2] => (
                                    hex(r1) * 16 + hex(r2),
                                    hex(g1) * 16 + hex(g2),
                                    hex(b1) * 16 + hex(b2),
                                ),
                                _ => {
                                    break 'color Err(LatexError(
                                        span,
                                        LatexErrKind::UnknownColor(KString::from_ref(
                                            color_description,
                                        )),
                                    ));
                                }
                            }
                        }
                        unexpected => {
                            break 'color Err(LatexError(
                                span,
                                LatexErrKind::UnknownColor(KString::from_ref(unexpected)),
                            ));
                        }
                    }
                } else {
                    let (color_name, span) = self.parse_string_literal(false)?;
                    let Some(color) = get_color(color_name) else {
                        break 'color Err(LatexError(
                            span,
                            LatexErrKind::UnknownColor(KString::from_ref(color_name)),
                        ));
                    };
                    color
                };
                let content = self.parse_sequence_if_in_sequence(
                    parse_as,
                    span,
                    SequenceEnd::AnyEndToken,
                    prev_class,
                    true,
                )?;
                let content = semantic::enrich(self.arena, &content);
                Ok(Node::Row {
                    nodes: self.arena.push_slice(&content),
                    attrs: RowAttrs {
                        color: Some(color),
                        ..RowAttrs::DEFAULT
                    },
                })
            }
            Token::Phantom(kind) => {
                let inner = self.parse_next(ParseAs::Arg)?;
                match kind {
                    PhantomKind::Full => Ok(Node::Phantom { node: inner }),
                    PhantomKind::H => Ok(Node::Padded {
                        node: self.arena.push(Node::Phantom { node: inner }),
                        width_0: false,
                        height_0: true,
                        left: None,
                        right: None,
                        voffset: None,
                    }),
                    PhantomKind::V => Ok(Node::Padded {
                        node: self.arena.push(Node::Phantom { node: inner }),
                        width_0: true,
                        height_0: false,
                        left: None,
                        right: None,
                        voffset: None,
                    }),
                }
            }
            Token::Style(style) => {
                let old_style = mem::replace(&mut self.state.style, style);
                let content = self.parse_sequence_if_in_sequence(
                    parse_as,
                    span,
                    SequenceEnd::AnyEndToken,
                    prev_class,
                    true,
                )?;
                self.state.style = old_style;
                let content = semantic::enrich(self.arena, &content);
                Ok(Node::Row {
                    nodes: self.arena.push_slice(&content),
                    attrs: RowAttrs {
                        style: Some(style),
                        ..RowAttrs::DEFAULT
                    },
                })
            }
            tok @ (Token::Subscript | Token::Superscript | Token::Prime(_)) => {
                let bounds = self
                    .get_bounds(Some((tok, span)))?
                    .ensure_no_explicit_limits()?;

                // We use an empty row as the base.
                let target = self.commit(Node::EMPTY_ROW);

                match bounds.try_wrap_node_subsup(target) {
                    Some(node) => Ok(node),
                    None => unreachable!(),
                }
            }
            // amsmath defines `\colon` as
            // `\nobreak\mskip2mu\mathpunct{}\nonscript\mkern-\thinmuskip{:}\mskip6muplus1mu\relax`,
            // which amounts to 2mu before and 6mu after an ordinary `:`, in all styles.
            Token::Colon => Ok(Node::Operator {
                op: symbol::COLON.as_op(),
                attrs: OpAttrs::empty(),
                roles: OpRoles::ROLE_INFIX,
                left: Some(MathSpacing::TwoMu),
                right: Some(MathSpacing::SixMu),
                size: None,
            }),
            Token::Dots => {
                let next_class = self.peek_class_token(parse_as)?;
                let next_token_is_mathbin_or_mathrel =
                    matches!(next_class, Class::BinaryOp | Class::Relation);
                self.tokens
                    .queue_in_front(if next_token_is_mathbin_or_mathrel {
                        &predefined::CDOTS
                    } else {
                        &predefined::DOTS
                    });
                return Ok(Parsed::Expansion);
            }
            Token::Prescript => {
                let sup = self.parse_next(ParseAs::Arg)?;
                let sub = self.parse_next(ParseAs::Arg)?;
                let base = self.parse_next(ParseAs::Arg)?;
                let pre = self
                    .arena
                    .alloc_multiscript_pairs(&[MultiscriptPair { sub, sup }]);
                Ok(Node::Multiscripts {
                    base,
                    pre,
                    post: &const { &[] },
                })
            }
            Token::Sideset => {
                // Collect arguments
                let (pre_bounds_limits, mut after_pre_bounds) = self.get_bounds_arg()?;
                let pre_bounds = pre_bounds_limits.ensure_no_explicit_limits()?;
                let (post_bounds_limits, mut after_post_bounds) = self.get_bounds_arg()?;
                // TeX allows `\limits` here, but no good way to represent it in MathML
                let post_bounds = post_bounds_limits.ensure_no_explicit_limits()?;
                let base = self.tokens.read_argument(false)?.into_one()?;

                // Construct node for base op
                let op = match *base.token() {
                    Token::OperatorWithLimits(op)
                        if matches!(op.category(), OpCategory::H | OpCategory::J) =>
                    {
                        op
                    }
                    _ => {
                        return Err(Box::new(LatexError(
                            base.span().into(),
                            LatexErrKind::ExpectedLargeOp,
                        )));
                    }
                };
                let has_movable_limits: bool = matches!(op.category(), OpCategory::J);
                let (left, right) = self.mathop_spacing(parse_as, prev_class, false)?;
                let attrs = if has_movable_limits {
                    OpAttrs::NO_MOVABLE_LIMITS
                } else {
                    OpAttrs::empty()
                };
                let op_node = self.arena.push(Node::Operator {
                    op: op.as_op(),
                    attrs,
                    roles: OpRoles::empty(),
                    size: None,
                    left,
                    right,
                });

                // Add `post_pre_bounds` tokens to op node
                let op_and_after_pre_bounds_node = if after_pre_bounds.is_empty() {
                    op_node
                } else {
                    after_pre_bounds.push(op_node);

                    self.arena.push(Node::Row {
                        nodes: self.arena.push_slice(&after_pre_bounds),
                        attrs: RowAttrs::DEFAULT,
                    })
                };

                // construct sidesetted node
                // FIXME: use `msub`/`msup`/`msubsup` where possible
                let pre = self.arena.alloc_multiscript_pairs(&[pre_bounds.into()]);
                let post = self.arena.alloc_multiscript_pairs(&[post_bounds.into()]);
                let sidesetted_node = Node::Multiscripts {
                    base: op_and_after_pre_bounds_node,
                    pre,
                    post,
                };

                // Add `post_pre_bounds` tokens to sidesetted node
                let sidesetted_with_after_post_bounds_node = if after_post_bounds.is_empty() {
                    sidesetted_node
                } else {
                    after_post_bounds.insert(0, self.arena.push(sidesetted_node));

                    Node::Row {
                        nodes: self.arena.push_slice(&after_post_bounds),
                        attrs: RowAttrs::DEFAULT,
                    }
                };

                // add trailing bounds to sidesettend node
                let trailing_bounds = self.get_bounds(None)?;
                if !trailing_bounds.bounds.is_trivial() {
                    let trailing_limits = trailing_bounds.limits();
                    let use_underover = matches!(trailing_limits, Some(LimitsKind::Always))
                        || (self.state.style == Style::Display
                            && matches!(trailing_limits, None | Some(LimitsKind::Display)));

                    if use_underover {
                        // construct node for under/overscripts
                        Ok(trailing_bounds
                            .bounds
                            .try_wrap_node_underover(
                                self.arena.push(sidesetted_with_after_post_bounds_node),
                            )
                            .unwrap_or_else(|| unreachable!()))
                    } else {
                        // construct node for super/subscripts
                        Ok(trailing_bounds
                            .bounds
                            .try_wrap_node_subsup(
                                self.arena.push(sidesetted_with_after_post_bounds_node),
                            )
                            .unwrap_or_else(|| unreachable!()))
                    }
                } else {
                    Ok(sidesetted_with_after_post_bounds_node)
                }
            }
            Token::Eoi => Err(LatexError(
                span.into(),
                LatexErrKind::ExpectedArgumentGotEOI,
            )),
            tok @ (Token::End(_) | Token::Right | Token::GroupEnd) => {
                if parse_as.in_sequence() {
                    let end = match tok {
                        Token::GroupEnd => EndToken::GroupClose,
                        Token::Right => EndToken::Right,
                        Token::End(_) => EndToken::End,
                        _ => unreachable!(),
                    };
                    Err(LatexError(span.into(), LatexErrKind::UnmatchedClose(end)))
                } else {
                    Err(LatexError(
                        span.into(),
                        LatexErrKind::ExpectedArgumentGotClose,
                    ))
                }
            }
            Token::Whitespace
            | Token::MathOrTextMode(_, _)
            | Token::VerticalLineDef(_)
            | Token::CustomCmdArg(_) => {
                // These tokens should have been skipped.
                // We report an internal error here.
                Err(LatexError(span.into(), LatexErrKind::Internal))
            }
            Token::TextMode(_) => Err(LatexError(span.into(), LatexErrKind::NotValidInMathMode)),
            Token::UnsupportedUnicodeMath(c) => Err(LatexError(
                span.into(),
                LatexErrKind::UnsupportedUnicodeMath(c),
            )),
            Token::XArrow(rel) => {
                // The leading and trailing 5mu spaces are ignored for character class
                // considerations; the class of the whole construct is that of a relation.
                class = Class::Relation;

                // Parse the over-argument in the same state the original token-stream
                // expansion used: `style` is set by the outer `\overset`, and
                // `right_boundary_hack` is set by the inner `\overset`'s target group.
                let old_style = mem::replace(&mut self.state.style, Style::Script);
                let old_boundary_hack = mem::replace(&mut self.state.right_boundary_hack, true);

                // Optional under-argument in square brackets (e.g. `\xrightarrow[a]{b}`),
                // handled in the same style as `\sqrt`'s optional degree argument.
                let next = self.next_token();
                let (under_arg, over_arg) = if let Ok(tokloc) = &next
                    && matches!(tokloc.token(), Token::SquareBracketOpen)
                {
                    let nodes = self.parse_nested_sequence(
                        EndToken::SquareBracketClose,
                        Class::Open,
                        false,
                    )?;
                    let under = semantic::enrich_to_node(self.arena, &nodes, false);
                    let over = self.parse_next(ParseAs::Arg)?;
                    (Some(under), over)
                } else {
                    let over = self.parse_token(next, ParseAs::Arg, Class::Default)?.1;
                    (None, over)
                };

                self.state.style = old_style;
                self.state.right_boundary_hack = old_boundary_hack;
                // The scripts belong to the whole construct and come after its arguments, so
                // they are parsed here, before the look-ahead (see `parse_token_and_scripts`).
                let (next_class, scripts) = self.get_next_class(parse_as)?;

                let pad = &const { Node::Space(LatexUnit::Em.length_with_unit(0.4286)) };
                let label_space = &const { Node::Space(LatexUnit::Em.length_with_unit(3.5)) };
                let over_label = self.commit(Node::Over {
                    symbol: label_space,
                    target: semantic::enrich_to_node(self.arena, &[pad, over_arg, pad], false),
                });

                // Stretchy relation: an arrow from the `A` relation category is stretchy
                // by default; otherwise we need to explicitly request stretching. The
                // spacing of the arrow is computed as for a plain `Token::Relation`, using
                // the classes of the characters surrounding the whole `\xarrow` construct
                // (the inner 5mu spaces are ignored for this).
                let attrs = match rel.category() {
                    RelCategory::A => OpAttrs::empty(),
                    RelCategory::Default | RelCategory::DandForceDefault => OpAttrs::STRETCHY_TRUE,
                };
                let (left, right) = self.state.relation_spacing(prev_class, next_class, false);
                let arrow = self.commit(Node::Operator {
                    op: rel.as_op(),
                    attrs,
                    roles: OpRoles::empty(),
                    left,
                    right,
                    size: None,
                });

                let center = if let Some(under_arg) = under_arg {
                    let under_label = self.commit(Node::Under {
                        symbol: label_space,
                        target: semantic::enrich_to_node(self.arena, &[pad, under_arg, pad], false),
                    });
                    self.commit(Node::UnderOver {
                        target: arrow,
                        under: under_label,
                        over: over_label,
                    })
                } else {
                    self.commit(Node::Over {
                        symbol: over_label,
                        target: arrow,
                    })
                };

                let outer_space = &const { Node::Space(LatexUnit::Mu.length_with_unit(5.0)) };
                let target = self.commit(Node::Row {
                    nodes: self.arena.push_slice(&[outer_space, center, outer_space]),
                    attrs: RowAttrs::DEFAULT,
                });
                return Ok(Parsed::Node(class, self.wrap_in_scripts(target, scripts)));
            }
            Token::CustomCmd(num_args, token_stream) => {
                self.count_expansion(span)?;
                self.read_cmd_args(num_args)?;
                self.tokens
                    .queue_body_substituting(token_stream, &self.state.cmd_args, span)?;
                return Ok(Parsed::Expansion);
            }
            Token::CustomCmdRef(source, num_args, _, start, end) => {
                self.count_expansion(span)?;
                self.read_cmd_args(num_args)?;
                if !self.tokens.queue_stored_body_substituting(
                    source,
                    start,
                    end,
                    &self.state.cmd_args,
                    span,
                )? {
                    return Err(Box::new(LatexError(span.into(), LatexErrKind::Internal)));
                }
                return Ok(Parsed::Expansion);
            }
            Token::CustomCmdArgInput(_) => Err(LatexError(
                span.into(),
                LatexErrKind::MacroParameterOutsideCustomCommand,
            )),
            Token::Dollar => Err(LatexError(span.into(), LatexErrKind::UnexpectedDollar)),
            // `\relax` produces no output, but it still has to produce a *node*, because it
            // may stand where a construct needs an argument: `x^\relax`, or `x^\nop` for a
            // command with an empty body. An empty row is what an empty argument produces
            // too, and MathML elements like `msup` need their children either way.
            // A `\relax` which is in a sequence rather than in an argument never gets here;
            // `handle_tokens_without_output` drops it before that.
            Token::Relax => Ok(Node::Row {
                nodes: &[],
                attrs: RowAttrs::DEFAULT,
            }),
            Token::UnresolvedCommand(name) => {
                // The name lives in the string pool, so we have to copy it out.
                let name = self.tokens.cmd_name(name);
                Ok(Node::UnknownCommand(self.arena.alloc_str(name)))
            }
            Token::MathChoice => {
                let chosen = match self.state.style {
                    Style::Display => 0,
                    Style::Text => 1,
                    Style::Script => 2,
                    Style::ScriptScript => 3,
                };
                // All four alternatives are read, but only the chosen one is queued; the
                // others are not typeset at all, unlike in LaTeX.
                self.read_cmd_args(4)?;
                self.tokens
                    .queue_arg_in_front(self.state.cmd_args.get(chosen), span)?;
                return Ok(Parsed::Expansion);
            }
            Token::MathChoiceInternal(_, choice) => {
                let token = choice.select(self.state.style);
                self.tokens.queue_in_front(&[TokSpan::new(token, span)]);
                return Ok(Parsed::Expansion);
            }
            Token::InternalStringLiteral(content) => {
                if let Some(tf) = self.state.transform.and_then(MathVariant::text_transform) {
                    let mut builder = self.buffer.get_builder();
                    for c in content.chars() {
                        builder.push_superchar(tf.transform_char(c, false));
                    }
                    Ok(Node::IdentifierStr(builder.finish(self.arena)))
                } else {
                    Ok(Node::IdentifierStr(content))
                }
            }
        };
        match node {
            Ok(n) => Ok(Parsed::Node(class, self.commit(n))),
            Err(e) => Err(Box::new(e)),
        }
    }

    /// Get the class of the next token while skipping bounds.
    ///
    /// If a bounds token is found, it is consumed and returned as part of the result.
    /// The bounds are only collected in a sequence, where the spacing matters.
    fn get_next_class(&mut self, parse_as: ParseAs) -> ParseResult<(Class, Bounds<'arena>)> {
        let bounds = if parse_as.in_sequence() {
            self.get_bounds(None)?.ensure_no_explicit_limits()?
        } else {
            Bounds::default()
        };
        let next_class = self.peek_class_token(parse_as)?;
        let next_class = if self.state.right_boundary_hack && matches!(next_class, Class::End) {
            Class::Default
        } else {
            next_class
        };
        Ok((next_class, bounds))
    }

    fn handle_operator(
        &mut self,
        operator: Operator,
        parse_as: ParseAs,
        prev_class: Class,
        next_class: Class,
    ) -> ParseResult<(Class, &'arena Node<'arena>)> {
        let operator = if matches!(self.state.transform, Some(MathVariant::BoldSymbol)) {
            bold_operator(operator)
        } else {
            operator
        };
        // In LaTeX, `\nabla` and `\partial` are ordinary symbols, but semantically, they are
        // applied to whatever follows them.
        let ord_roles = if matches!(
            operator,
            Operator::Ord(symbol::NABLA)
                | Operator::ForceOrd(
                    symbol::MATHEMATICAL_ITALIC_PARTIAL_DIFFERENTIAL
                        | symbol::MATHEMATICAL_BOLD_NABLA
                        | symbol::MATHEMATICAL_BOLD_ITALIC_PARTIAL_DIFFERENTIAL
                )
        ) {
            OpRoles::ROLE_PREFIX
        } else {
            OpRoles::ROLE_INFIX
        };
        let class;
        let node: Node = match operator {
            Operator::Rel(relation) => {
                class = Class::Relation;
                let attrs = relation_attrs(relation.category());
                let (left, right) = self.state.relation_spacing(prev_class, next_class, false);
                Node::Operator {
                    op: relation.as_op(),
                    attrs,
                    roles: OpRoles::ROLE_INFIX,
                    left,
                    right,
                    size: None,
                }
            }
            Operator::Punct(punc) => {
                class = Class::Punctuation;
                let (left, right) = self.state.punctuation_spacing(next_class, false);
                Node::Operator {
                    op: punc.as_op(),
                    attrs: OpAttrs::empty(),
                    // Punctuation separates formulas; it can't be, e.g., the argument of `\sin`.
                    roles: OpRoles::ROLE_INFIX,
                    left,
                    right,
                    size: None,
                }
            }
            Operator::ForcePunct(op) => {
                class = Class::Punctuation;
                let (left, right) = self.state.punctuation_spacing(next_class, true);
                Node::Operator {
                    op,
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_PREFIX | OpRoles::ROLE_INFIX | OpRoles::ROLE_POSTFIX,
                    left,
                    right,
                    size: None,
                }
            }
            Operator::Ord(ord) => 'ord: {
                class = Class::Default;
                if matches!(ord, symbol::VERTICAL_LINE)
                    && let Some(vld) = self.state.vertical_line_def
                {
                    let mut attrs = OpAttrs::FORM_INFIX;
                    // For vertical line, `form="infix"` implies relation spacing, so we can set
                    // spacing to `None` in order to get relation spacing.
                    let (stretchy, spacing) = match vld {
                        VerticalLineDef::OpSpacingStretchy => (true, Some(MathSpacing::ThreeMu)),
                        VerticalLineDef::RelSpacingStretchy => (true, None),
                        VerticalLineDef::RelSpacing => (false, None),
                    };
                    // `form="infix"` also implies `stretchy="false"`, so we have to explicitly set
                    // `stretchy="true"` if the vertical line is stretchy.
                    if stretchy {
                        attrs |= OpAttrs::STRETCHY_TRUE;
                    }
                    break 'ord Node::Operator {
                        op: ord.as_op(),
                        attrs,
                        roles: OpRoles::ROLE_INFIX,
                        left: spacing,
                        right: spacing,
                        size: None,
                    };
                }
                let attrs = if matches!(
                    ord.category(),
                    OrdCategory::F
                        | OrdCategory::G
                        | OrdCategory::FG
                        | OrdCategory::FGandForceDefault
                ) {
                    // Category F+G operators will stretch in pre- and postfix positions,
                    // so we explicitly set the stretchy attribute to false to prevent that.
                    OpAttrs::STRETCHY_FALSE
                } else {
                    OpAttrs::empty()
                };
                let (left, right) = if matches!(
                    ord.category(),
                    OrdCategory::KButUsedToBeB | OrdCategory::FGandForceDefault
                ) {
                    // Category B and ForceDefault have non-zero spacing.
                    // We suppress this by setting the spacing to zero.
                    (Some(MathSpacing::Zero), Some(MathSpacing::Zero))
                } else {
                    (None, None)
                };
                Node::Operator {
                    op: ord.as_op(),
                    roles: ord_roles,
                    attrs,
                    left,
                    right,
                    size: None,
                }
            }
            Operator::ForceOrd(op) => {
                class = Class::Default;
                Node::Operator {
                    op,
                    attrs: OpAttrs::empty(),
                    roles: ord_roles,
                    left: Some(MathSpacing::Zero),
                    right: Some(MathSpacing::Zero),
                    size: None,
                }
            }
            Operator::Bin(binary_op) => {
                let spacing = self.state.bin_op_spacing(
                    parse_as.requires_spacing(),
                    prev_class,
                    next_class,
                    false,
                );
                class = if matches!(spacing, Some(MathSpacing::Zero)) {
                    // If the spacing is zero, this operator behaves like an ordinary symbol in
                    // terms of spacing.
                    Class::Default
                } else {
                    Class::BinaryOp
                };
                Node::Operator {
                    op: binary_op.as_op(),
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    left: spacing,
                    right: spacing,
                    size: None,
                }
            }
            Operator::ForceBin(op) => {
                let spacing = self.state.bin_op_spacing(
                    parse_as.requires_spacing(),
                    prev_class,
                    next_class,
                    true,
                );
                class = if matches!(spacing, Some(MathSpacing::Zero)) {
                    // If the spacing is zero, this operator behaves like an ordinary symbol in
                    // terms of spacing.
                    Class::Default
                } else {
                    Class::BinaryOp
                };
                Node::Operator {
                    op,
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    left: spacing,
                    right: spacing,
                    size: None,
                }
            }
            Operator::Inner(op) => {
                class = Class::Inner;
                let (left, right) = self.state.mathinner_spacing(prev_class, next_class, false);
                Node::Operator {
                    op: op.as_op(),
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX | OpRoles::ROLE_PREFIX | OpRoles::ROLE_POSTFIX,
                    left,
                    right,
                    size: None,
                }
            }
            Operator::ForceInner(op) => {
                class = Class::Inner;
                let (left, right) = self.state.mathinner_spacing(prev_class, next_class, true);
                Node::Operator {
                    op,
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::empty(),
                    left,
                    right,
                    size: None,
                }
            }
            Operator::ForceRel(op) => {
                class = Class::Relation;
                let (left, right) = if parse_as.requires_spacing() {
                    self.state.relation_spacing(prev_class, next_class, true)
                } else {
                    // Don't add spacing if it is ignored anyway.
                    (None, None)
                };
                Node::Operator {
                    op,
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    left,
                    right,
                    size: None,
                }
            }
            Operator::ForceOpen(op, _) => {
                class = Class::Open;
                Node::Operator {
                    op,
                    attrs: OpAttrs::FORM_PREFIX,
                    roles: OpRoles::ROLE_OPEN,
                    left: Some(MathSpacing::Zero),
                    right: Some(MathSpacing::Zero),
                    size: None,
                }
            }
            Operator::ForceClose(op, _) => {
                class = Class::Close;
                Node::Operator {
                    op,
                    attrs: OpAttrs::FORM_POSTFIX,
                    roles: OpRoles::ROLE_CLOSE,
                    left: Some(MathSpacing::Zero),
                    right: Some(MathSpacing::Zero),
                    size: None,
                }
            }
            ref tok @ (Operator::Open(paren) | Operator::Close(paren)) => {
                let open = matches!(tok, Operator::Open(_));
                if open {
                    class = Class::Open;
                } else {
                    class = Class::Default;
                }
                let mut attrs = if matches!(
                    paren.category(),
                    OrdCategory::FG | OrdCategory::FGandForceDefault | OrdCategory::DE
                ) {
                    // For these categories of symbol, both prefix and postfix forms exist, so we
                    // explicitly set the form attributes based on the token type (Open vs Close).
                    // For `FGandForceDefault`, the form attribute also affects spacing.
                    if open {
                        OpAttrs::FORM_PREFIX
                    } else {
                        OpAttrs::FORM_POSTFIX
                    }
                } else {
                    OpAttrs::empty()
                };
                if matches!(
                    paren.category(),
                    OrdCategory::F
                        | OrdCategory::G
                        | OrdCategory::FG
                        | OrdCategory::FGandForceDefault
                ) {
                    // Symbols from these categories are automatically stretchy,
                    // so we have to explicitly disable that here.
                    attrs |= OpAttrs::STRETCHY_FALSE;
                }
                let roles = if open {
                    OpRoles::ROLE_OPEN
                } else {
                    OpRoles::ROLE_CLOSE
                };
                Node::Operator {
                    op: paren.as_op(),
                    attrs,
                    roles,
                    left: None,
                    right: None,
                    size: None,
                }
            }
        };
        Ok((class, self.commit(node)))
    }

    /// Parse a `\newcommand` definition and register the new command.
    ///
    /// How far the definition reaches depends on
    /// [`global_group`](crate::MathCoreConfig::global_group): in the global group, it is
    /// available for the rest of the document, including the math snippets which come after
    /// this one; otherwise it is forgotten at the end of this snippet.
    ///
    /// The `mode` decides what happens when the name is (not) already defined:
    /// `\providecommand` parses the definition as usual and then throws it away if the name is
    /// taken, and `\renewcommand` requires the name to be taken and overwrites the definition.
    ///
    /// The body is recorded by name: a command in it means whatever its name means when the
    /// command being defined here is expanded, not what it meant while the body was being read.
    /// A body which mentions the command it is the body of therefore recurses, as it does in
    /// LaTeX, and is stopped by the expansion limit rather than by the old definition.
    fn define_command(&mut self, mode: DefineMode) -> ParseResult<()> {
        // The name of the new command, optionally wrapped in braces.
        let braced = matches!(self.tokens.peek().token(), Token::GroupBegin);
        if braced {
            self.next_token()?;
        }
        // We have to bypass the usual rejection of unknown commands here, because the name of
        // a command which doesn't exist yet is exactly what we are looking for.
        let name_tokspan = self.tokens.next_allowing_unresolved_command()?;
        // The name to register the definition under, and whether it replaces an existing
        // definition. `None` means throwing the definition away, which is what
        // `\providecommand` does when the name is already taken.
        let target = match *name_tokspan.token() {
            Token::UnresolvedCommand(name) => {
                if matches!(mode, DefineMode::Renew) {
                    return Err(Box::new(LatexError(
                        name_tokspan.span().into(),
                        LatexErrKind::CommandNotDefined,
                    )));
                }
                // The name lives in a string pool which doesn't outlive this snippet, so we
                // have to copy it out.
                let name = self.arena.alloc_str(self.tokens.cmd_name(name));
                Some((name, false))
            }
            // Any other token means that the name was already defined.
            _ => {
                // The name the token came from, which is `None` if it didn't come from a
                // command at all.
                let name = name_tokspan.name();
                let span: Range<usize> = name_tokspan.span().into();
                let Some(name) = name else {
                    return Err(Box::new(LatexError(
                        span,
                        LatexErrKind::ExpectedCommandName,
                    )));
                };
                match mode {
                    DefineMode::New => {
                        return Err(Box::new(LatexError(
                            span,
                            LatexErrKind::CommandAlreadyDefined,
                        )));
                    }
                    DefineMode::Provide => None,
                    // The name may belong to a builtin command or to a macro from the
                    // configuration; in both cases, the new definition shadows the old one,
                    // because resolution looks in the document's definitions first.
                    DefineMode::Renew => Some((name, true)),
                }
            }
        };
        if braced {
            let tokspan = self.next_token()?;
            if !matches!(tokspan.token(), Token::GroupEnd) {
                return Err(Box::new(LatexError(
                    tokspan.span().into(),
                    LatexErrKind::ExpectedExactlyOneToken,
                )));
            }
        }

        // The number of arguments, e.g. `[1]`. (Optional arguments are not supported.)
        let num_args = if matches!(self.tokens.peek().token(), Token::SquareBracketOpen) {
            self.next_token()?;
            let tokspan = self.next_token()?;
            let num_args = match *tokspan.token() {
                Token::Digit(digit) => digit.to_digit(10).unwrap_or(0) as u8,
                _ => {
                    return Err(Box::new(LatexError(
                        tokspan.span().into(),
                        LatexErrKind::InvalidParameterNumber,
                    )));
                }
            };
            let tokspan = self.next_token()?;
            if !matches!(tokspan.token(), Token::SquareBracketClose) {
                return Err(Box::new(LatexError(
                    tokspan.span().into(),
                    LatexErrKind::InvalidParameterNumber,
                )));
            }
            num_args
        } else {
            0
        };

        // The body. We must not consume the opening `{` here, because that would make the
        // token queue load the first token of the body while macro parameters are still
        // disallowed; `record_macro_body` takes care of the braces instead.
        let mut body_tokspans = Vec::new();
        if matches!(self.tokens.peek().token(), Token::GroupBegin) {
            self.tokens.record_macro_body(&mut body_tokspans)?;
            // `record_macro_body` leaves the closing `}` for us.
            self.next_token()?;
        } else {
            let queued = self.tokens.next_keeping_name()?;
            if matches!(queued.token(), Token::Eoi) {
                return Err(Box::new(LatexError(
                    queued.span().into(),
                    LatexErrKind::ExpectedArgumentGotEOI,
                )));
            }
            // A body which isn't a group consists of a single token.
            body_tokspans.push(queued);
        }

        let (body, first_class) = self.tokens.map_recorded_tokens(body_tokspans, num_args)?;

        let Some((name, replace)) = target else {
            // `\providecommand` for a command which already exists: the definition we just
            // parsed is discarded.
            return Ok(());
        };
        if !self.tokens.define(
            name,
            num_args,
            &body,
            first_class,
            replace,
            false,
            name_tokspan.span(),
        )? {
            // The name came from an unresolved command, so it cannot be in the store already:
            // the names which are defined are resolved when they are read, and the buffered
            // tokens are re-resolved whenever something is defined.
            return Err(Box::new(LatexError(
                name_tokspan.span().into(),
                LatexErrKind::Internal,
            )));
        }
        Ok(())
    }

    /// Parse `\def\a#1#2{...}`, TeX's way of defining a command.
    ///
    /// The body means the same thing as the body of a `\newcommand`: it is recorded by name,
    /// so it follows later redefinitions of the names in it. What differs is the syntax and
    /// that an existing meaning of the name is replaced without complaint, as it is in TeX.
    ///
    /// Delimited parameters are not supported, so the parameter text may only be a run of
    /// `#1`, `#2`, ... followed by the braced body. Whitespace within the parameter text is a
    /// delimiter in TeX, so it is rejected here rather than skipped.
    ///
    /// With `is_global` (`\gdef` or `\global\def`), the definition goes into the store which
    /// outlives the snippet, and whatever it refers to in the local store is copied there
    /// along with it.
    fn def_command(&mut self, is_global: bool) -> ParseResult<()> {
        let (name, name_span) = self.tokens.read_definition_name(self.arena)?;

        // Whitespace between the name and the parameter text is skipped.
        // Buf after this point, whitespace is significant. (It can also be used as delimiter).
        while matches!(self.tokens.peek_any_token().token(), Token::Whitespace) {
            self.tokens.next_any_token()?;
        }

        // The parameter text, which ends where the body begins.
        let mut num_args = 0u8;
        loop {
            let tokspan = self.tokens.peek_any_token();
            match *tokspan.token() {
                // The `{` must be left for `record_macro_body` below.
                Token::GroupBegin => break,
                Token::CustomCmdArgInput(arg_num) => {
                    if arg_num != num_args {
                        return Err(Box::new(LatexError(
                            tokspan.span().into(),
                            LatexErrKind::UnexpectedParameterNumber {
                                expected: num_args + 1,
                                actual: arg_num + 1,
                            },
                        )));
                    }
                    num_args += 1;
                    self.tokens.next_any_token()?;
                }
                Token::Eoi => {
                    return Err(Box::new(LatexError(
                        tokspan.span().into(),
                        LatexErrKind::ExpectedArgumentGotEOI,
                    )));
                }
                // Anything else would be a delimiter, whitespace included. We must not consume
                // it, because an unknown command here would be reported as such instead.
                _ => {
                    return Err(Box::new(LatexError(
                        tokspan.span().into(),
                        LatexErrKind::DelimitedParameters,
                    )));
                }
            }
        }

        let mut body_tokspans = Vec::new();
        self.tokens.record_macro_body(&mut body_tokspans)?;
        // `record_macro_body` leaves the closing `}` for us.
        self.next_token()?;
        let (body, first_class) = self.tokens.map_recorded_tokens(body_tokspans, num_args)?;

        // `\def` never complains about an existing meaning, so it always replaces; `define`
        // then never returns `false`.
        self.tokens.define(
            name,
            num_args,
            &body,
            first_class,
            true,
            is_global,
            name_span,
        )?;
        Ok(())
    }

    /// Parse the `\global` prefix, which only `\let` and `\def` may follow.
    ///
    /// `\global` makes the definition after it outlive the snippet even when the conversion
    /// doesn't run in the global group; in the global group it changes nothing, because every
    /// definition outlives the snippet there anyway.
    fn global_prefix(&mut self) -> ParseResult<()> {
        loop {
            let tokspan = self.tokens.next()?;
            match tokspan.token() {
                Token::Let => return self.let_command(true),
                // `\global\gdef` is allowed, and means the same as `\gdef`.
                Token::Def(_) => return self.def_command(true),
                // `\global\global\let` is allowed, as it is in LaTeX.
                Token::Global => {}
                Token::Eoi => {
                    return Err(Box::new(LatexError(
                        tokspan.span().into(),
                        LatexErrKind::ExpectedArgumentGotEOI,
                    )));
                }
                _ => {
                    return Err(Box::new(LatexError(
                        tokspan.span().into(),
                        LatexErrKind::CannotBeUsedHere {
                            got: LimitedUsabilityToken::Global,
                            correct_place: Place::BeforeDefinition,
                        },
                    )));
                }
            }
        }
    }

    /// Parse `\let\a=\b`, which gives `\a` the meaning `\b` has right now.
    ///
    /// Unlike the body of a `\newcommand`, the meaning is *not* recorded by name: `\let`
    /// binds what the source means at this point and keeps it, which is what makes it useful
    /// for holding on to a definition one is about to replace.
    ///
    /// With `global`, the definition goes into the store which outlives the snippet, and
    /// whatever it refers to in the local store is copied there along with it.
    fn let_command(&mut self, is_global: bool) -> ParseResult<()> {
        let (name, name_span) = self.tokens.read_definition_name(self.arena)?;

        // The `=` between the two names is optional. We compare instead of matching, because
        // `peek` doesn't unwrap `Token::MathOrTextMode`, which is how `=` arrives from the
        // lexer, whereas it arrives bare from the body of a custom command.
        if matches!(
            self.tokens.peek().token().unwrap_math_ref(),
            Token::Operator(Operator::Rel(symbol::EQUALS_SIGN))
        ) {
            self.next_token()?;
        }

        let src = self.tokens.next()?;
        let (token, span) = src.into_parts();
        match token {
            Token::Eoi => {
                return Err(Box::new(LatexError(
                    span.into(),
                    LatexErrKind::ExpectedArgumentGotEOI,
                )));
            }
            // We require resolved commands here for `\let`.
            Token::UnresolvedCommand(name) => {
                let name = self.tokens.cmd_name(name);
                return Err(Box::new(LatexError(
                    span.into(),
                    LatexErrKind::UnknownCommand(KString::from_ref(name)),
                )));
            }
            _ => {}
        }
        let first_class = token.class();
        let body = [RecordedToken::Token(token)];
        // `\let` never complains about an existing meaning, so it always replaces; `define`
        // then never returns `false`.
        self.tokens
            .define(name, 0, &body, first_class, true, is_global, name_span)?;
        Ok(())
    }

    /// Account for one expansion of a custom command, and give up if there were too many.
    ///
    /// A command may expand to itself, directly or through other commands, in which case
    /// expanding it would never end. We don't try to recognize that; we just stop when a
    /// snippet has had more expansions than any reasonable one needs.
    fn count_expansion(&mut self, span: Span) -> ParseResult<()> {
        let Some(left) = self.state.expansions_left.checked_sub(1) else {
            return Err(Box::new(LatexError(
                span.into(),
                LatexErrKind::TooManyExpansions,
            )));
        };
        self.state.expansions_left = left;
        Ok(())
    }

    /// Read the arguments of a custom command, ready to be substituted into its body.
    ///
    /// The arguments are read as raw token streams; nothing in them is expanded here. They
    /// are only needed until the body has been queued, so they go straight into the one
    /// buffer, overwriting the arguments of whichever command was expanded before.
    fn read_cmd_args(&mut self, num_args: u8) -> ParseResult<()> {
        self.state.cmd_args.clear();
        for arg_num in 0..num_args {
            // The tokens keep the names they came from, so that an argument which is
            // substituted into a `\newcommand` can be recorded by name like any other token.
            // `MathOrTextMode` is not unwrapped, because the argument may end up in text mode
            // or in a string literal, just like the tokens of an argument in braces.
            let queued = self.tokens.next_non_whitespace_keeping_name()?;
            match queued.token() {
                Token::GroupBegin => {
                    self.tokens
                        .record_group(self.state.cmd_args.buffer(), true)?;
                }
                Token::Eoi => {
                    return Err(Box::new(LatexError(
                        queued.span().into(),
                        LatexErrKind::ExpectedArgumentGotEOI,
                    )));
                }
                // An argument which isn't a group consists of a single token.
                _ => self.state.cmd_args.push(queued),
            }
            self.state.cmd_args.finish_arg(arg_num);
        }
        Ok(())
    }

    /// Same as `parse_token`, but also gets the next token.
    #[inline]
    fn parse_next(&mut self, parse_as: ParseAs) -> ParseResult<&'arena Node<'arena>> {
        let token = self.next_token();
        self.parse_token(token, parse_as, parse_as.initial_prev_class())
            .map(|(_, node)| node)
    }

    /// Parse the bounds of an integral, sum, or product.
    /// These bounds are preceeded by `_`, `^`, or `'`.
    /// `first` should be `Some(Token::Underscore | Token::Circumflex | Token::Prime)`
    /// to indicate that one of these was already consumed as a start of the bound,
    /// or `None` otherwise.
    fn get_bounds(
        &mut self,
        first: Option<(Token, Span)>,
    ) -> ParseResult<BoundsWithLimits<'arena>> {
        let span = first
            .as_ref()
            .map_or_else(|| self.tokens.peek().span(), |(_, s)| *s);
        self.with_depth(span, |this| this.get_bounds_inner(first))
    }

    fn get_bounds_inner(
        &mut self,
        mut first: Option<(Token, Span)>,
    ) -> ParseResult<BoundsWithLimits<'arena>> {
        core::debug_assert_matches!(
            first,
            Some((Token::Subscript | Token::Superscript | Token::Prime(_), _)) | None
        );

        let mut ret: BoundsWithLimits = BoundsWithLimits::default();

        loop {
            // retrieve and consume next token
            let (next_token, next_span) = first
                .as_ref()
                .map(|(tok, span)| (tok, *span))
                .unwrap_or_else(|| {
                    let tok = self.tokens.peek();
                    (tok.token(), tok.span())
                });
            let next_token = next_token.unwrap_math_ref();
            if matches!(
                next_token,
                Token::Subscript | Token::Superscript | Token::Prime(_) | Token::Limits(_)
            ) {
                let token = *next_token;
                // consume the token we're currently looking at
                if first.take().is_none() {
                    self.tokens.next()?;
                }
                // parse it into a bound
                let (bound_starter_kind, bound_to_replace) = match token {
                    Token::Superscript => (BoundStarterKind::Circumflex, &mut ret.bounds.1),
                    Token::Prime(kind) => (BoundStarterKind::Prime(kind), &mut ret.bounds.1),
                    Token::Subscript => (BoundStarterKind::Underscore, &mut ret.bounds.0),
                    Token::Limits(kind) => {
                        ret.limits_span = Some((kind, next_span));
                        continue;
                    }
                    _ => unreachable!(),
                };

                let node = self.get_sub_or_sup(bound_starter_kind)?;
                if bound_to_replace.replace(node).is_some() {
                    return Err(Box::new(LatexError(
                        next_span.into(),
                        LatexErrKind::DuplicateSubOrSup,
                    )));
                }
            } else {
                // we are done!
                break Ok(ret);
            }
        }
    }

    /// Helper for parsing `\sideset`.
    /// Get bounds that are an argument to a macro
    /// (either wrapped in braces, or a single bare `'`).
    /// The group can contain additional tokens after the bounds;
    /// these are returned in the tuple's second element.
    fn get_bounds_arg(
        &mut self,
    ) -> ParseResult<(BoundsWithLimits<'arena>, Vec<&'arena Node<'arena>>)> {
        let first_span = self.tokens.peek().span();
        self.with_depth(first_span, Self::get_bounds_arg_inner)
    }

    fn get_bounds_arg_inner(
        &mut self,
    ) -> ParseResult<(BoundsWithLimits<'arena>, Vec<&'arena Node<'arena>>)> {
        let first = self.tokens.peek();
        let first_span = first.span();
        match *first.token().unwrap_math_ref() {
            Token::Prime(prime_kind) => {
                self.tokens.next()?;
                Ok((
                    BoundsWithLimits {
                        bounds: Bounds(None, Some(prime_kind.to_node())),
                        limits_span: None,
                    },
                    Vec::new(),
                ))
            }
            Token::GroupBegin => {
                self.tokens.next()?; // skip over group begin token

                let bounds = self.get_bounds(None)?;
                let after_bounds =
                    self.parse_nested_sequence(EndToken::GroupClose, Class::Open, false)?;
                Ok((bounds, after_bounds))
            }
            Token::Limits(kind) => {
                self.tokens.next()?;
                Ok((
                    BoundsWithLimits {
                        bounds: Bounds(None, None),
                        limits_span: Some((kind, first_span)),
                    },
                    Vec::new(),
                ))
            }
            _ => {
                let next = self.parse_next(ParseAs::Arg)?;
                Ok((
                    BoundsWithLimits {
                        bounds: Bounds(None, None),
                        limits_span: None,
                    },
                    vec![next],
                ))
            }
        }
    }

    /// Parse the node after a `_` or `^` token.
    /// (We assume that token was already consumed.)
    fn get_sub_or_sup(&mut self, mut kind: BoundStarterKind) -> ParseResult<&'arena Node<'arena>> {
        let mut nodes = Vec::with_capacity(1);

        if let BoundStarterKind::Prime(prime_kind) = kind {
            let mut primes: Vec<(PrimeDirection, usize)> =
                vec![(prime_kind.direction(), prime_kind.count())];

            let followed_by_circumflex = loop {
                // We use `peek_any_token` here because primes can't be separated by whitespace
                // from each other or from a `^` that follows
                let next_tok = self.tokens.peek_any_token().token().unwrap_math_ref();

                match next_tok {
                    Token::Prime(new_kind) => {
                        let last = primes.last_mut().unwrap();
                        if last.0 == new_kind.direction() {
                            last.1 += new_kind.count();
                        } else {
                            primes.push((new_kind.direction(), new_kind.count()));
                        }
                    }
                    Token::Superscript => break true,
                    _ => break false,
                }

                self.tokens.next_any_token()?;
            };

            for (direction, count) in primes {
                let primes_arr: &[OrdLike] = match direction {
                    PrimeDirection::Forward => &[
                        symbol::PRIME,
                        symbol::DOUBLE_PRIME,
                        symbol::TRIPLE_PRIME,
                        symbol::QUADRUPLE_PRIME,
                    ],
                    PrimeDirection::Reversed => &[
                        symbol::REVERSED_PRIME,
                        symbol::REVERSED_DOUBLE_PRIME,
                        symbol::REVERSED_TRIPLE_PRIME,
                    ],
                };

                // If we have between 1 and 4 primes, we can use the predefined prime operators.
                if let Some(op) = primes_arr.get(count - 1) {
                    nodes.push(self.commit(Node::Operator {
                        op: op.as_op(),
                        attrs: OpAttrs::empty(),
                        roles: OpRoles::empty(),
                        left: None,
                        right: None,
                        size: None,
                    }));
                } else {
                    nodes.push(self.commit(Node::Operator {
                        op: primes_arr[0].as_op(),
                        attrs: OpAttrs::empty(),
                        roles: OpRoles::empty(),
                        left: None,
                        right: None,
                        size: None,
                    }));
                    for _ in 1..count {
                        nodes.push(&const { Node::Space(Length::new(-0.0833, LengthUnit::Em)) });
                        nodes.push(self.commit(Node::Operator {
                            op: primes_arr[0].as_op(),
                            attrs: OpAttrs::empty(),
                            roles: OpRoles::empty(),
                            left: None,
                            right: None,
                            size: None,
                        }));
                    }
                }
            }

            if followed_by_circumflex {
                // continue below
                self.tokens.next_any_token()?;
                kind = BoundStarterKind::Circumflex;
            }
        }

        if !matches!(kind, BoundStarterKind::Prime(_)) {
            let next = self.tokens.next()?;
            match next.token() {
                Token::Subscript | Token::Superscript | Token::Prime(_) => {
                    return Err(Box::new(LatexError(
                        next.span().into(),
                        LatexErrKind::BoundFollowedByBound,
                    )));
                }
                Token::Eoi => {
                    return Err(Box::new(LatexError(
                        next.span().into(),
                        LatexErrKind::ExpectedArgumentGotEOI,
                    )));
                }
                _ => (),
            }
            let old_style = self.state.style;
            self.state.style = old_style.scriptify();
            let node = self.parse_token(Ok(next), ParseAs::Arg, Class::Default)?.1;
            self.state.style = old_style;
            nodes.push(node);
        }

        let ret_node = if nodes.len() == 1 {
            nodes[0]
        } else {
            self.arena.push(Node::Row {
                nodes: self.arena.push_slice(&nodes),
                attrs: RowAttrs::DEFAULT,
            })
        };

        Ok(ret_node)
    }

    /// Wrap `content` in stretchy delimiters as a `mathinner` atom, like `\left...\right` does.
    ///
    /// This collects any sub- or superscripts and adds the spacing that a `mathinner` atom has
    /// to its neighbors.
    fn inner_fence(
        &mut self,
        content: Vec<&'arena Node<'arena>>,
        open: Option<StretchableOp>,
        close: Option<StretchableOp>,
        parse_as: ParseAs,
        prev_class: Class,
    ) -> ParseResult<Node<'arena>> {
        let options = FenceOptions {
            open,
            close,
            ..FenceOptions::default()
        };
        if !parse_as.in_sequence() {
            return Ok(fenced(self.arena, content, options));
        }
        // The spacing has to go outside of any sub- or superscripts, so we collect them
        // before looking at the next class.
        let (next_class, bounds) = self.get_next_class(parse_as)?;
        let (left, right) = self.state.mathinner_spacing(prev_class, next_class, true);
        // The delimiters have zero spacing by default, so we only need to set non-zero
        // spacing explicitly.
        let left = left.filter(|s| *s != MathSpacing::Zero);
        let right = right.filter(|s| *s != MathSpacing::Zero);
        if bounds.is_trivial() {
            // Realize the spacing with `lspace`/`rspace` on the delimiters.
            return Ok(fenced(
                self.arena,
                content,
                FenceOptions {
                    outer_left: left,
                    outer_right: right,
                    ..options
                },
            ));
        }
        // With scripts, an `rspace` on the closing delimiter would end up between the delimiter
        // and the scripts, so we pad the scripted element instead. We avoid `<mpadded>` where
        // possible, because it interacts badly with accents in Firefox.
        let fence = self.commit(fenced(
            self.arena,
            content,
            FenceOptions {
                outer_left: left,
                ..options
            },
        ));
        let Some(scripted) = bounds.try_wrap_node_subsup(fence) else {
            unreachable!("bounds are not trivial");
        };
        Ok(if right.is_some() {
            Node::Padded {
                node: self.commit(scripted),
                width_0: false,
                height_0: false,
                left: None,
                right,
                voffset: None,
            }
        } else {
            scripted
        })
    }

    /// Whether the bounds of a pseudo-operator like `\lim` should be rendered with
    /// `<munder>`/`<mover>` (as opposed to `<msub>`/`<msup>`).
    ///
    /// Instead of relying on `movablelimits`, we decide this based on the current style.
    /// (The name of the operator is rendered as `<mi>`, which doesn't support `movablelimits`.)
    fn pseudo_op_uses_underover(
        &self,
        bounds: Bounds<'arena>,
        limits: Option<LimitsKind>,
        limits_by_default: bool,
    ) -> bool {
        match (limits, limits_by_default) {
            _ if bounds.is_trivial() => false,
            (None, true) | (Some(LimitsKind::Display), _) => self.state.style == Style::Display,
            (None, false) | (Some(LimitsKind::Never), _) => false,
            (Some(LimitsKind::Always), _) => true,
        }
    }

    fn mathop_spacing(
        &mut self,
        parse_as: ParseAs,
        prev_class: Class,
        explicit: bool,
    ) -> ParseResult<(Option<MathSpacing>, Option<MathSpacing>)> {
        if matches!(parse_as, ParseAs::Arg) {
            // A lone argument like in `\frac\sin2` has no neighbors to be spaced from.
            // (An `ArgWithSpace` gets its zero spacing from the classes below instead.)
            let spacing = explicit.then_some(MathSpacing::Zero);
            return Ok((spacing, spacing));
        }
        // We re-determine the next class here, because the next token may have changed
        // because we discarded bounds tokens.
        let next_class = self.peek_class_token(parse_as)?;
        Ok((
            if matches!(
                prev_class,
                Class::Relation
                    | Class::Punctuation
                    | Class::Operator
                    | Class::Inner
                    | Class::BinaryOp
                    | Class::Open
            ) {
                Some(MathSpacing::Zero)
            } else if explicit {
                Some(MathSpacing::ThreeMu)
            } else {
                None
            },
            if matches!(
                next_class,
                Class::Relation | Class::Punctuation | Class::Open | Class::Close | Class::End
            ) || (matches!(self.state.style, Style::Script | Style::ScriptScript)
                && matches!(next_class, Class::Inner))
            {
                Some(MathSpacing::Zero)
            } else if explicit {
                Some(MathSpacing::ThreeMu)
            } else {
                None
            },
        ))
    }

    #[inline]
    fn merge_and_transform_letters(
        &mut self,
    ) -> ParseResult<Option<(Class, &'arena Node<'arena>)>> {
        let Some(tf) = self.state.transform else {
            return Ok(None);
        };
        let mut builder = self.buffer.get_builder();
        let mut num_chars = 0usize;
        // We store the first character separately, because if we only collect
        // one character, we need it as a `SuperChar` and not as a `String`.
        let mut first_char: Option<SuperChar> = None;

        // Loop until we find a non-letter token.
        while let tok = self.tokens.peek().token().unwrap_math_ref()
            && match tok {
                Token::Letter(_, _) | Token::UprightLetter(_, _) => true,
                // Symbols like `\alpha` are only affected by some variants. If they are not
                // affected, they have to be in their own `<mi>`, so that they're still italic.
                Token::Symbol(_, _) => tf.applies_to_all_symbols(),
                // Don't collect digits in normal math variant.
                Token::Digit(_) => !matches!(tf, MathVariant::Normal),
                _ => false,
            }
        {
            let ch: SuperChar = match *tok {
                Token::Letter(ch, _) | Token::UprightLetter(ch, _) | Token::Digit(ch) => ch.into(),
                Token::Symbol(ch, _) => ch,
                _ => unreachable!(),
            };
            let is_upright = matches!(tok, Token::UprightLetter(_, _));
            let c = if let Some(tf) = tf.text_transform() {
                tf.transform(ch, is_upright)
            } else {
                ch
            };
            builder.push_superchar(c);
            if first_char.is_none() {
                first_char = Some(c);
            }
            num_chars += 1;
            // Get the next token for the next iteration.
            self.tokens.next()?;
        }
        // If we collected at least one letter, commit it to the arena and return
        // the corresponding AST node.
        let Some(ch) = first_char else {
            return Ok(None);
        };
        let node = self.arena.push(if num_chars == 1 {
            let attr = if matches!(tf, MathVariant::Normal) {
                LetterAttr::ForcedUpright
            } else {
                LetterAttr::Default
            };
            Node::IdentifierChar(ch, attr)
        } else {
            Node::IdentifierStr(builder.finish(self.arena))
        });
        Ok(Some((Class::Default, node)))
    }

    /// Parse the bare dimension argument of `\kern`, `\mkern`, `\hskip`, or `\mskip`,
    /// e.g. `1.5em` in `\kern1.5em`.
    ///
    /// The argument consists of an optional sign, digits with at most one decimal
    /// separator (`.` or `,`), and a two-letter unit. The unit need not be followed
    /// by whitespace: `x\kern1emx` is valid. Whitespace is allowed before the number
    /// and before the unit, but not within them: `\mkern 1 mu` is valid,
    /// but `\kern1 1em` is not.
    fn parse_kern_or_skip(&mut self, kind: UnitKind, span_end: usize) -> ParseResult<Node<'arena>> {
        let mut arg_start: Option<usize> = None;
        let mut arg_end = span_end;

        // An optional sign.
        let mut is_negative = false;
        if let &Token::MathOrTextMode(_, sign @ ('+' | '-')) = self.tokens.peek().token() {
            is_negative = sign == '-';
            let span = self.tokens.next()?.span();
            arg_start.get_or_insert(span.start());
            arg_end = span.end();
        }

        // The value: digits with at most one decimal separator (`.` or `,`).
        let mut buf = String::new();
        let mut in_number = false;
        loop {
            // Whitespace may precede the number, but it also ends the number,
            // so we only skip whitespace before the first digit.
            let tok = if in_number {
                self.tokens.peek_any_token().token()
            } else {
                self.tokens.peek().token()
            };
            let ch = match tok {
                Token::Digit(digit) => *digit,
                &FULL_STOP_TOKEN | &Token::MathOrTextMode(_, ',') => '.',
                _ => break,
            };
            buf.push(ch);
            let span = self.tokens.next()?.span();
            in_number = true;
            arg_start.get_or_insert(span.start());
            arg_end = span.end();
        }
        let value: &str = &buf;
        if value.is_empty() {
            return Err(Box::new(LatexError(
                arg_start.unwrap_or(span_end)..arg_end,
                LatexErrKind::ExpectedLength("".into()),
            )));
        }

        // The unit: exactly two letters.
        let mut unit = [0u8; 2];
        let mut unit_start: Option<usize> = None;
        for i in 0..unit.len() {
            // Whitespace may precede the unit, but the two letters of the unit
            // must not be separated by whitespace.
            let tokloc = if i == 0 {
                self.tokens.peek()
            } else {
                self.tokens.peek_any_token()
            };
            let peek_span = tokloc.span();
            let unit_char = if let &Token::Letter(c, _) = tokloc.token()
                && c.is_ascii_alphabetic()
            {
                Some(c)
            } else {
                None
            };
            let Some(unit_char) = unit_char else {
                let start = unit_start.unwrap_or(peek_span.start());
                let unit_str = core::str::from_utf8(&unit[..i]).unwrap_or("");
                return Err(Box::new(LatexError(
                    start..peek_span.start(),
                    LatexErrKind::InvalidUnit(KString::from_ref(unit_str)),
                )));
            };
            unit[i] = unit_char as u8;
            let span = self.tokens.next()?.span();
            unit_start.get_or_insert(span.start());
            arg_end = span.end();
        }
        let unit = core::str::from_utf8(&unit).unwrap_or("");

        let unit_span = unit_start.unwrap_or(arg_end)..arg_end;
        let Ok(latex_unit) = LatexUnit::try_from(unit) else {
            return Err(Box::new(LatexError(
                unit_span,
                LatexErrKind::InvalidUnit(KString::from_ref(unit)),
            )));
        };
        let math_unit_expected = matches!(kind, UnitKind::MathUnits);
        if latex_unit.is_math_unit() != math_unit_expected {
            return Err(Box::new(LatexError(
                unit_span,
                LatexErrKind::IllegalUnit {
                    unit: KString::from_ref(unit),
                    math_unit_expected,
                },
            )));
        }
        let arg_span = arg_start.unwrap_or(span_end)..arg_end;
        let Some(mut value) = limited_float_parse(value) else {
            buf.push_str(unit);
            return Err(Box::new(LatexError(
                arg_span,
                LatexErrKind::ExpectedLength(buf.into()),
            )));
        };
        if is_negative {
            value = -value;
        }
        Ok(Node::Space(latex_unit.length_with_unit(value)))
    }

    /// Turn a snippet from [`Self::extract_text`] into a text node (or a hyperlink, for `\url`
    /// and `\href`),
    /// shifted vertically if the snippet has a vertical offset.
    fn text_snippet_to_node(
        &mut self,
        TextSnippet(text_style, text_size, text_voffset, text, href): TextSnippet<'arena>,
    ) -> &'arena Node<'arena> {
        let text_node = if let Some(href) = href {
            Node::AHref(self.arena.alloc_ahref(AHref {
                href,
                text,
                text_style,
                text_size,
            }))
        } else {
            Node::Text {
                text_style,
                text_size,
                text,
            }
        };
        let voffset = text_voffset
            .filter(|voffset| *voffset != LengthSet::zero())
            .map(|tv| self.arena.alloc_length_set(tv));
        self.commit(if voffset.is_some() {
            Node::Padded {
                node: self.commit(text_node),
                width_0: false,
                height_0: false,
                left: None,
                right: None,
                voffset,
            }
        } else {
            text_node
        })
    }

    /// Parse an argument consisting only of (limited) ASCII characters into a string.
    ///
    /// If `url` is `true`, the escaped characters `\%` and `\#` are also accepted and
    /// turned into `%` and `#`, and spaces are ignored, as in the argument of `\url`.
    pub(super) fn parse_string_literal(
        &mut self,
        url: bool,
    ) -> Result<(&'arena str, Range<usize>), Box<LatexError>> {
        let (tokens, span) = match self.tokens.read_argument(true)? {
            MacroArgument::Group(tokens, span) => (tokens, span),
            MacroArgument::Token(tokspan) => {
                if let (Token::InternalStringLiteral(content), span) = tokspan.into_parts() {
                    return Ok((content, span.into()));
                } else {
                    let span = tokspan.span();
                    (vec![tokspan], span.into())
                }
            }
        };
        let mut builder = self.buffer.get_builder();
        // The tokens come out of the queue, so any custom command among them has already
        // been expanded, arguments and all.
        for tokspan in tokens {
            let (tok, span) = tokspan.into_parts();
            let ch = match tok {
                Token::Letter(
                    ch @ (symbol::PERCENT_SIGN | symbol::NUMBER_SIGN),
                    Mode::MathOrText,
                ) if url => Some(ch),
                // Like the `url` package, we ignore spaces in URLs.
                Token::Whitespace if url => continue,
                tok => recover_limited_ascii(tok),
            };
            let Some(ch) = ch else {
                return Err(Box::new(LatexError(
                    span.into(),
                    LatexErrKind::ExpectedAscii,
                )));
            };
            builder.push_char(ch);
        }
        Ok((builder.finish(self.arena), span))
    }

    fn peek_class_token(&mut self, parse_as: ParseAs) -> ParseResult<Class> {
        match parse_as {
            ParseAs::Sequence | ParseAs::ContinueSequence => {}
            // The spacing is ignored anyway.
            ParseAs::Arg => return Ok(Class::Default),
            // The argument is a math list of its own, which ends after this one token,
            // no matter what follows the argument.
            ParseAs::ArgWithSpace => return Ok(Class::End),
        }
        let (token_idx, class) = self.tokens.peek_class_token()?;
        if let Some(vld) = self.state.vertical_line_def
            && matches!(
                self.tokens
                    .get_token_by_index(token_idx)
                    .map(TokSpan::token),
                Some(Token::MathOrTextMode(
                    Token::Operator(Operator::Ord(symbol::VERTICAL_LINE)),
                    '|'
                ))
            )
        {
            Ok(match vld {
                VerticalLineDef::RelSpacing => Class::Default,
                VerticalLineDef::OpSpacingStretchy | VerticalLineDef::RelSpacingStretchy => {
                    Class::Close
                }
            })
        } else {
            Ok(class)
        }
    }
}

impl ParserState<'_> {
    fn relation_spacing(
        &self,
        prev_class: Class,
        next_class: Class,
        force: bool,
    ) -> (Option<MathSpacing>, Option<MathSpacing>) {
        (
            if matches!(
                prev_class,
                Class::Relation | Class::Open | Class::Punctuation
            ) || matches!(self.style, Style::Script | Style::ScriptScript)
            {
                Some(MathSpacing::Zero)
            } else if force {
                Some(MathSpacing::FiveMu) // force relation spacing
            } else {
                None
            },
            if matches!(
                next_class,
                Class::Relation | Class::Punctuation | Class::Close | Class::End
            ) || matches!(self.style, Style::Script | Style::ScriptScript)
            {
                Some(MathSpacing::Zero)
            } else if force {
                Some(MathSpacing::FiveMu) // force relation spacing
            } else {
                None
            },
        )
    }

    fn bin_op_spacing(
        &self,
        requires_spacing: bool,
        prev_class: Class,
        next_class: Class,
        force: bool,
    ) -> Option<MathSpacing> {
        if !requires_spacing {
            None
        } else if matches!(
            prev_class,
            Class::Relation | Class::Punctuation | Class::BinaryOp | Class::Operator | Class::Open
        ) || matches!(
            next_class,
            Class::Relation | Class::Punctuation | Class::Close | Class::End
        ) || matches!(self.style, Style::Script | Style::ScriptScript)
        {
            Some(MathSpacing::Zero)
        } else if force {
            Some(MathSpacing::FourMu) // force binary op spacing
        } else {
            None
        }
    }

    fn punctuation_spacing(
        &self,
        next_class: Class,
        force: bool,
    ) -> (Option<MathSpacing>, Option<MathSpacing>) {
        let left = force.then_some(MathSpacing::Zero);

        let right = if matches!(next_class, Class::End)
            || matches!(self.style, Style::Script | Style::ScriptScript)
        {
            Some(MathSpacing::Zero)
        } else if force {
            Some(MathSpacing::ThreeMu)
        } else {
            None
        };

        (left, right)
    }

    fn mathinner_spacing(
        &self,
        prev_class: Class,
        next_class: Class,
        force: bool,
    ) -> (Option<MathSpacing>, Option<MathSpacing>) {
        // For `Class::Inner`, the spacing is already provided by the previous atom's right side.
        let left = if matches!(
            prev_class,
            Class::Relation
                | Class::Punctuation
                | Class::Operator
                | Class::BinaryOp
                | Class::Open
                | Class::Inner
        ) || matches!(self.style, Style::Script | Style::ScriptScript)
        {
            Some(MathSpacing::Zero)
        } else if force {
            Some(MathSpacing::ThreeMu)
        } else {
            None
        };
        let right = if matches!(
            next_class,
            Class::Relation | Class::BinaryOp | Class::Close | Class::End
        ) || (matches!(self.style, Style::Script | Style::ScriptScript)
            && !matches!(next_class, Class::Operator))
        {
            Some(MathSpacing::Zero)
        } else if force {
            Some(MathSpacing::ThreeMu)
        } else {
            None
        };
        (left, right)
    }
}

// Turn a vector of nodes into a single node.
//
// This is done either by returning the single node if there is only one,
// or by creating a row node if there are multiple nodes.
pub(crate) fn node_vec_to_node<'arena>(
    arena: &'arena Arena,
    nodes: &[&'arena Node<'arena>],
) -> &'arena Node<'arena> {
    if let [single] = nodes {
        single
    } else {
        let nodes = arena.push_slice(nodes);
        arena.push(Node::Row {
            nodes,
            attrs: RowAttrs::DEFAULT,
        })
    }
}

/// Get the attributes for a middle operator (which needs to stretch symmetrically).
fn middle_stretch_attrs(op: StretchableOp) -> OpAttrs {
    match op.stretchy {
        Stretchy::PrePostfix | Stretchy::Never => OpAttrs::STRETCHY_TRUE,
        Stretchy::AlwaysAsymmetric => OpAttrs::SYMMETRIC_TRUE,
        Stretchy::Always => OpAttrs::empty(),
    }
}

fn extract_delimiter(tok: TokSpan, location: DelimiterModifier) -> ParseResult<StretchableOp> {
    let (tok, span) = tok.into_parts();
    const SQ_L_BRACKET: StretchableOp =
        StretchableOp::from_ord(symbol::LEFT_SQUARE_BRACKET).unwrap();
    const SQ_R_BRACKET: StretchableOp =
        StretchableOp::from_ord(symbol::RIGHT_SQUARE_BRACKET).unwrap();
    let delim = match tok {
        Token::Operator(operator) => match operator {
            Operator::Ord(op) | Operator::Open(op) | Operator::Close(op) => {
                StretchableOp::from_ord(op)
            }
            Operator::Rel(rel) => StretchableOp::from_rel(rel),
            Operator::ForceOpen(op, stretch) | Operator::ForceClose(op, stretch) => {
                StretchableOp::from_force_stretchy(op, stretch)
            }
            _ => None,
        },
        Token::SquareBracketOpen => Some(SQ_L_BRACKET),
        Token::SquareBracketClose => Some(SQ_R_BRACKET),
        _ => None,
    };
    let Some(delim) = delim else {
        return Err(Box::new(LatexError(
            span.into(),
            LatexErrKind::ExpectedDelimiter(location),
        )));
    };
    Ok(delim)
}

/// The bold form which `\boldsymbol` gives to an operator, if Unicode has one.
///
/// The bold forms aren't in the operator dictionary, so they are forced to have no spacing.
const fn bold_operator(operator: Operator) -> Operator {
    match operator {
        Operator::Ord(symbol::NABLA) => Operator::ForceOrd(symbol::MATHEMATICAL_BOLD_NABLA),
        Operator::ForceOrd(symbol::MATHEMATICAL_ITALIC_PARTIAL_DIFFERENTIAL) => {
            Operator::ForceOrd(symbol::MATHEMATICAL_BOLD_ITALIC_PARTIAL_DIFFERENTIAL)
        }
        _ => operator,
    }
}

fn relation_attrs(rel_category: symbol::RelCategory) -> OpAttrs {
    match rel_category {
        // Category A relations are stretchy by default; we explicitly
        // disable stretching for them.
        RelCategory::A => OpAttrs::STRETCHY_FALSE,
        RelCategory::Default => OpAttrs::empty(),
        // To get the right spacing on `DandForceDefault` relations, we have to
        // explicitly set the form to "infix".
        RelCategory::DandForceDefault => OpAttrs::FORM_INFIX,
    }
}

/// sub, sup
#[derive(Clone, Copy, Debug, Default)]
struct Bounds<'arena>(Option<&'arena Node<'arena>>, Option<&'arena Node<'arena>>);

impl<'arena> Bounds<'arena> {
    const fn is_trivial(self) -> bool {
        matches!(self, Self(None, None))
    }

    /// Returns `None` if the bounds are trivial
    fn try_wrap_node_underover(&self, node: &'arena Node<'arena>) -> Option<Node<'arena>> {
        match self {
            Self(None, None) => None,
            Self(Some(under), Some(over)) => Some(Node::UnderOver {
                target: node,
                under,
                over,
            }),
            Self(Some(symbol), None) => Some(Node::Under {
                target: node,
                symbol,
            }),
            Self(None, Some(symbol)) => Some(Node::Over {
                target: node,
                symbol,
            }),
        }
    }

    /// Returns `None` if the bounds are trivial
    fn try_wrap_node_subsup(&self, node: &'arena Node<'arena>) -> Option<Node<'arena>> {
        match self {
            Self(None, None) => None,
            Self(Some(sub), Some(sup)) => Some(Node::SubSup {
                target: node,
                sub,
                sup,
            }),
            Self(Some(symbol), None) => Some(Node::Sub {
                target: node,
                symbol,
            }),
            Self(None, Some(symbol)) => Some(Node::Sup {
                target: node,
                symbol,
            }),
        }
    }
}

impl<'arena> From<Bounds<'arena>> for MultiscriptPair<'arena> {
    fn from(bounds: Bounds<'arena>) -> Self {
        Self {
            sub: bounds.0.unwrap_or(&Node::EMPTY_ROW),
            sup: bounds.1.unwrap_or(&Node::EMPTY_ROW),
        }
    }
}

/// Return type of [`Parser::get_bounds_arg`].
#[derive(Clone, Copy, Debug, Default)]
struct BoundsWithLimits<'arena> {
    /// The bounds at the start of the arg
    bounds: Bounds<'arena>,
    /// The span of the `Limits` token applying to the bounds,
    /// if it was present
    limits_span: Option<(LimitsKind, Span)>,
}

impl<'arena> BoundsWithLimits<'arena> {
    /// Returns the bounds in this [`BoundsWithLimits`]
    /// if it has no `\limits`/`\nolimits`/`\displaylimits`,
    /// or an error otherwise.
    fn ensure_no_explicit_limits(self) -> ParseResult<Bounds<'arena>> {
        if let Some((limits_kind, limits_span)) = self.limits_span {
            Err(Box::new(LatexError(
                limits_span.into(),
                LatexErrKind::CannotBeUsedHere {
                    got: limits_kind.into(),
                    correct_place: Place::AfterBigOp,
                },
            )))
        } else {
            Ok(self.bounds)
        }
    }

    fn limits(self) -> Option<LimitsKind> {
        self.limits_span.map(|ls| ls.0)
    }
}

#[cfg(test)]
mod tests {
    use insta::assert_ron_snapshot;

    use crate::global_state::GlobalState;

    use super::*;

    #[test]
    fn ast_test() {
        let problems = [
            ("slightly_more_complex_fraction", r"\frac123"),
            ("frac_with_subscript", r"\frac12_x"),
            ("integral_with_reversed_limits", r"\int\limits^1_0 dx"),
            ("matrix", r"\begin{pmatrix} x \\ y \end{pmatrix}"),
            (
                "matrix_incomplete_row",
                r"\begin{matrix} 1 & 2 \\ \hline 3 \\ \end{matrix}",
            ),
            ("number_with_dot", r"3.14"),
            ("number_with_dot_at_end", r"3.14."),
            ("number_with_two_inner_dots", r"3..14"),
            ("number_with_dot_and_letter", r"4.x"),
            ("sqrt_number_with_dot", r"\sqrt{4.}"),
            ("sqrt_degree_and_number", r"\sqrt[3]21"),
            ("sqrt_subscript", r"\sqrt x_i"),
            ("sqrt_subscript_and_degree", r"\sqrt[3] x_i"),
            ("double_prime", r"f''"),
            ("textbf", r"\textbf{abc}"),
            ("mathit_greek", r"\mathit{\Alpha\Beta}"),
            ("mathrm_mathit_nested", r"\mathrm{\mathit{a}b}"),
            ("mathrm_mathit_nested_multi", r"\mathrm{ab\mathit{cd}ef}"),
            ("mathit_mathrm_nested", r"\mathit{\mathrm{a}b}"),
            ("mathit_of_max", r"\mathit{ab \max \alpha\beta}"),
            ("boldsymbol_greek_var", r"\boldsymbol{\Gamma\varGamma}"),
            ("mathit_func", r"\mathit{ab \log cd}"),
            ("mathrm_subscript", r"\mathrm{x_x y_y}"),
            ("mathrm_sqrt", r"\mathrm{\sqrt xy}"),
            ("big_paren", r"\big("),
            ("sub_big_paren", r"x_\big("),
            ("pmod_subscript", r"\pmod{3}_4"),
            ("sub_number", r"x_123"),
            ("text_number", r"\text123"),
            ("operatorname_number", r"\operatorname123"),
            ("number_after_underscore", r"x_12"),
            ("number_after_circumflex", r"x^12"),
            ("number_after_lim", r"\sum\limits_12"),
            ("number_after_overbrace", r"\overbrace12"),
            ("number_with_spaces", r"1 2  3    4"),
            ("number_with_spaces_with_dots", r"1 2. 3  ,  4"),
            ("number_with_spaces_in_text", r"\text{1 2  3    4}"),
            ("comment", "\\text{% comment}\n\\%as}"),
            ("colon_fusion_in_subscript", r"x_:\equiv, x_:="),
            ("colon_fusion_stop", r":2=:="),
            ("scriptstyle_without_braces", r"x\scriptstyle y"),
            (
                "displaystyle_ended_by_right",
                r"\left(\displaystyle \int\right)\int",
            ),
            (
                "displaystyle_ended_by_end",
                r"\begin{matrix}\sum\displaystyle\sum\end{matrix}",
            ),
            ("overset_digits", r"\overset12"),
            ("genfrac", r"\genfrac(){1pt}{0}{1}{2}"),
            ("mspace", r"\mspace{1mu}"),
            ("cancel", r"\cancel{abc}"),
            ("sum_relation", r"{\sum = 4}"),
            ("int_relation", r"{\int = 4}"),
            ("int_bounds_relation", r"{\int_0^\infty = 4}"),
            ("phantom_full", r"\phantom{a}"),
            ("mathstrut", r"\mathstrut"),
        ];
        // The display environments make up a whole equation, so they are only allowed in
        // block equations.
        let block_problems = [(
            "align_numbered",
            r"\begin{align} a \\ b \tag{x} \end{align}",
        )];
        let problems = problems
            .into_iter()
            .map(|problem| (problem, MathDisplay::Inline))
            .chain(
                block_problems
                    .into_iter()
                    .map(|problem| (problem, MathDisplay::Block)),
            );
        let parser_cfg = crate::ParserConfig::default();
        for ((name, problem), display) in problems {
            let arena = Arena::new();
            let mut state = GlobalState::default();
            let l = Lexer::new(problem);
            let mut p = Parser::new(l, &arena, &parser_cfg, &mut state, display).unwrap();
            let ast = p.parse().expect("Parsing failed");
            assert_ron_snapshot!(name, &ast, problem);
        }
    }

    #[test]
    fn ast_from_token_stream_test() {
        use crate::token::Token::{
            CustomSpace, GroupBegin, GroupEnd, InternalStringLiteral, Letter, Text,
        };
        let problems: [(&'static str, &'static [Token]); 3] = [
            (
                "text_internal_string_literal",
                &[Text(None), InternalStringLiteral("hi")],
            ),
            (
                "text_internal_string_literal_and_other",
                &[
                    Text(None),
                    GroupBegin,
                    const { Letter('a', Mode::MathOrText) },
                    InternalStringLiteral("hi"),
                    GroupEnd,
                ],
            ),
            (
                "space_internal_string_literal",
                &[
                    CustomSpace(UnitKind::TextUnits),
                    InternalStringLiteral("3em"),
                ],
            ),
        ];
        let parser_cfg = crate::ParserConfig::default();
        for (name, problem) in problems.into_iter() {
            let arena = Arena::new();
            let mut state = GlobalState::default();
            let l = Lexer::new("");
            let mut p =
                Parser::new(l, &arena, &parser_cfg, &mut state, MathDisplay::Inline).unwrap();
            p.tokens.queue_in_front(problem);
            let ast = p.parse().expect("Parsing failed");
            let problem = format!("{:?}", problem);
            assert_ron_snapshot!(name, &ast, &problem);
        }
    }

    #[test]
    fn string_literal_test() {
        let literal = r#" !"'()*+,-./012:;<=>?@`ABCabc|"#;
        let input = format!("{{{}}}", literal);
        let arena = Arena::new();
        let parser_cfg = crate::ParserConfig::default();
        let mut state = GlobalState::default();
        let l = Lexer::new(&input);
        let mut p = Parser::new(l, &arena, &parser_cfg, &mut state, MathDisplay::Inline).unwrap();
        let parsed = p
            .parse_string_literal(false)
            .unwrap_or_else(|e| panic!("failed with error '{}'", e));
        assert_eq!(parsed.0, literal);
    }

    #[test]
    fn url_string_literal_test() {
        let parse = |input: &str, url: bool| {
            let arena = Arena::new();
            let parser_cfg = crate::ParserConfig::default();
            let mut state = GlobalState::default();
            let l = Lexer::new(input);
            let mut p =
                Parser::new(l, &arena, &parser_cfg, &mut state, MathDisplay::Inline).unwrap();
            p.parse_string_literal(url).map(|(s, _)| s.to_owned()).ok()
        };
        let input = r"{https://example.com/a\%20b ?c=d&e_f~g\#frag }";
        assert_eq!(
            parse(input, true).as_deref(),
            Some("https://example.com/a%20b?c=d&e_f~g#frag")
        );
        assert_eq!(parse(input, false), None);
    }
}
