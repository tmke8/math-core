//! Infers the invisible operators for math equations.
//!
//! Some of the rules in this file are lifted from MathGrammar in LaTeXML,
//! but with significant simplification. In particular, they try to
//! infer '\u{2062}' (invisible times), but we don't, because it's too much
//! work to do correctly (and even LaTeXML gets it wrong in a few cases).
//!
//! Maybe that's a bad idea, and we should bite the bullet and use a
//! semantic IR? We'd have to parse things like `a + 2 \bmod b`, recognizing
//! `\bmod` as an infix operator, which isn't how we currently do it.
//!
//! The approach to parsing mostly comes from [matklad's][1] guide to PRATT parsing.
//!
//! [1]: https://matklad.github.io/2020/04/13/simple-but-powerful-pratt-parsing.html
use alloc::{vec, vec::Vec};

use crate::parser::node_vec_to_node;
use mathml_renderer::arena::Arena;
use mathml_renderer::ast::Node;
use mathml_renderer::attribute::{LetterAttr, MathSpacing, OpAttrs, OpRoles, RowAttrs};
use mathml_renderer::length::Length;
use mathml_renderer::symbol::FUNCTION_APPLICATION;

/// How deeply prefix operators, function names and brackets can be nested within one row.
///
/// Input without any nesting for the parser can still be nested here: every `\nabla` in
/// `\nabla\nabla\nabla x` applies to all that follows it. Beyond this depth, prefix operators and
/// opening brackets are treated like ordinary symbols, and function names as having no argument, so
/// that long input can't overflow the call stack.
const MAX_DEPTH: u32 = 64;

/// How many levels of [`MAX_DEPTH`] a function name takes up.
///
/// Unlike prefix operators and brackets, function names lead to nested nodes, and rendering those is
/// recursive as well. Rows can also be nested in each other, up to [`crate::MaxDepth`], in which
/// case the depths of all of them add up. So function names have to be limited more strictly.
const FUNCTION_DEPTH: u32 = 8;

pub struct EnrichParseResult<'arena> {
    consumed: usize,
    replaced_with: Option<Vec<&'arena Node<'arena>>>,
}

/// Opening brackets without a closing one.
///
/// Such a bracket is found by reading to the end of the input. It is then an atom, and everything
/// after it is read again. Without this record, every one of them would double the work.
#[derive(Default)]
struct Unclosed {
    /// Where they are, by the length of the input from there on.
    known: Vec<bool>,
    /// How many opening brackets are being read.
    reading: usize,
    /// The end was reached inside a bracket: the brackets around it have no closing one either,
    /// so reading them stops here.
    stop: bool,
}

impl Unclosed {
    fn insert(&mut self, rest: usize) {
        if self.known.len() <= rest {
            self.known.resize(rest + 1, false);
        }
        self.known[rest] = true;
        self.stop = self.reading > 0;
    }
}

/// Convenience function to enrich and pass into a row.
pub fn enrich_to_node<'arena>(
    arena: &'arena Arena,
    input: &'_ [&'arena Node<'arena>],
    reset_spacing: bool,
) -> &'arena Node<'arena> {
    if reset_spacing
        && let [single] = input
        && let Node::Operator {
            op, attrs, roles, ..
        } = **single
    {
        return arena.push(Node::Operator {
            op,
            attrs,
            roles,
            left: None,
            right: None,
            size: None,
        });
    }
    node_vec_to_node(arena, &enrich(arena, input))
}

/// The base parsing function, which operates on a list of plain LaTeX AST
/// nodes and turns out another list of AST nodes, but enriched with invisible
/// operators.
pub fn enrich<'arena>(
    arena: &'arena Arena,
    input: &'_ [&'arena Node<'arena>],
) -> Vec<&'arena Node<'arena>> {
    let mut unclosed = Unclosed::default();
    let mut lhs: EnrichParseResult<'arena> = enrich_formula(arena, input, 0, 0, &mut unclosed);
    while lhs.consumed < input.len() {
        let rhs: EnrichParseResult =
            enrich_formula(arena, &input[lhs.consumed..], 0, 0, &mut unclosed);
        if rhs.consumed == 0 {
            // Failed to parse. Just add it to the end and keep going.
            if let Some(lhs_replaced_with) = lhs.replaced_with.as_mut() {
                lhs_replaced_with.push(input[lhs.consumed]);
            }
            lhs.consumed += 1;
            continue;
        }
        if lhs.replaced_with.is_some() || rhs.replaced_with.is_some() {
            let mut lhs_replaced_with = lhs
                .replaced_with
                .take()
                .unwrap_or_else(|| input[..lhs.consumed].to_vec());
            lhs_replaced_with.extend_from_slice(
                rhs.replaced_with
                    .as_ref()
                    .map(|r| &r[..])
                    .unwrap_or(&input[lhs.consumed..][..rhs.consumed]),
            );
            lhs.replaced_with = Some(lhs_replaced_with);
        }
        lhs.consumed += rhs.consumed;
    }

    lhs.replaced_with
        .unwrap_or_else(|| input[..lhs.consumed].to_vec())
}

/// Enriches a single formula.
///
/// Returns early if it reaches an operator that binds tighter than `min_bp`.
///
/// `depth` counts the prefix operators, function names and brackets that the formula is inside of;
/// see [`MAX_DEPTH`]. Infix operators don't count, because each one nested in another
/// binds tighter, and there are only a few binding powers.
fn enrich_formula<'tmp, 'arena>(
    arena: &'arena Arena,
    input: &'tmp [&'arena Node<'arena>],
    min_bp: u8,
    depth: u32,
    unclosed: &mut Unclosed,
) -> EnrichParseResult<'arena> {
    let mut lhs: EnrichParseResult<'arena> = {
        let mut lhs = EnrichParseResult {
            consumed: 0,
            replaced_with: None,
        };
        // include spaces in the LHS without affecting precedence
        while let Some(Node::Space(..)) = input.get(lhs.consumed) {
            // lhs.replaced_with is definitely None at this point
            lhs.consumed += 1;
        }
        if lhs.consumed >= input.len() {
            return lhs;
        }
        let bracketed = enrich_bracketed(arena, &input[lhs.consumed..], depth, unclosed);
        if unclosed.stop {
            return lhs;
        }
        let new_lhs = if let Some(lhs_bracketed) = bracketed {
            lhs_bracketed
        } else if let Some(lhs_prefix) =
            enrich_prefix(arena, &input[lhs.consumed..], depth, unclosed)
        {
            lhs_prefix
        } else if let Some(lhs_fn) =
            enrich_pseudo_operator(arena, &input[lhs.consumed..], depth, unclosed)
        {
            lhs_fn
        } else if infix_binding_power(input[lhs.consumed]).is_some() {
            // Bust out if this is an infix operator.
            // Let the caller deal with it.
            return EnrichParseResult {
                consumed: 0,
                replaced_with: None,
            };
        } else {
            // LHS is an atom
            EnrichParseResult {
                consumed: 1,
                replaced_with: None,
            }
        };
        if lhs.replaced_with.is_some() || new_lhs.replaced_with.is_some() {
            let lhs_replaced_with = lhs.replaced_with.get_or_insert_with(|| {
                let mut lhs_replaced_with = Vec::new();
                lhs_replaced_with.extend_from_slice(&input[..lhs.consumed]);
                lhs_replaced_with
            });
            if let Some(mut new_lhs_replaced_with) = new_lhs.replaced_with {
                lhs_replaced_with.append(&mut new_lhs_replaced_with);
            } else {
                lhs_replaced_with.extend_from_slice(&input[lhs.consumed..][..new_lhs.consumed]);
            }
        }
        lhs.consumed += new_lhs.consumed;
        lhs
    };
    while !unclosed.stop
        && let Some([op, ..]) = input.get(lhs.consumed..)
    {
        // include spaces in the RHS without affecting precedence
        if let Node::Space(..) = op {
            // lhs.replaced_with is definitely None at this point
            lhs.consumed += 1;
            if let Some(lhs_replaced_with) = lhs.replaced_with.as_mut() {
                lhs_replaced_with.push(op);
            }
        } else if let Some((bp_l, ())) = postfix_binding_power(op) {
            if bp_l < min_bp {
                break;
            }
            if let Some(lhs_replaced_with) = lhs.replaced_with.as_mut() {
                lhs_replaced_with.push(op);
            }
            lhs.consumed += 1;
        } else {
            let (bp_r, push_op) = if let Some((bp_l, bp_r)) = infix_binding_power(op) {
                if bp_l < min_bp {
                    break;
                }
                lhs.consumed += 1;
                (bp_r, true)
            } else {
                let (bp_l, bp_r) = INFIX_BINDING_POWER_INVISIBLE_TIMES;
                if bp_l < min_bp {
                    break;
                }
                (bp_r, false)
            };
            let rhs: EnrichParseResult<'arena> =
                enrich_formula(arena, &input[lhs.consumed..], bp_r, depth, unclosed);
            if lhs.replaced_with.is_some() || rhs.replaced_with.is_some() {
                let mut lhs_replaced_with = lhs
                    .replaced_with
                    .map(|mut lhs_replaced_with| {
                        if push_op {
                            lhs_replaced_with.push(op);
                        }
                        lhs_replaced_with
                    })
                    .unwrap_or_else(|| input[..lhs.consumed].to_vec());
                if let Some(mut rhs_replaced_with) = rhs.replaced_with {
                    lhs_replaced_with.append(&mut rhs_replaced_with);
                } else {
                    lhs_replaced_with.extend_from_slice(&input[lhs.consumed..][..rhs.consumed]);
                }
                lhs.replaced_with = Some(lhs_replaced_with);
            }
            lhs.consumed += rhs.consumed;
        }
    }
    lhs
}

// LHS starts with a parenthesized list
// (1 + 2) * 3
// ^^^^^^^
fn enrich_bracketed<'tmp, 'arena>(
    arena: &'arena Arena,
    input: &'tmp [&'arena Node<'arena>],
    depth: u32,
    unclosed: &mut Unclosed,
) -> Option<EnrichParseResult<'arena>> {
    if input.is_empty() || depth >= MAX_DEPTH {
        return None;
    }
    let open = match operator(input.first()?)? {
        Node::Operator { roles, .. } if roles.contains(OpRoles::ROLE_OPEN) => input[0],
        _ => return None,
    };
    if unclosed.known.get(input.len()) == Some(&true) {
        return None;
    }
    let mut lhs: EnrichParseResult<'arena> = EnrichParseResult {
        consumed: 0,
        replaced_with: None,
    };
    lhs.consumed += 1;
    // OpRoles::ROLE_CLOSE has an infix binding power of 0, so that it can parse as an infix
    // operator when it's unmatched.
    //
    // So, if we set min_bp to 1, enrich_formula will return control back to us if it finds one.
    unclosed.reading += 1;
    let rhs: EnrichParseResult<'arena> =
        enrich_formula(arena, &input[lhs.consumed..], 1, depth + 1, unclosed);
    unclosed.reading -= 1;
    let next = input.get(lhs.consumed + rhs.consumed);
    if unclosed.stop || next.is_none() {
        unclosed.insert(input.len());
        return None;
    }
    let close = match operator(next?)? {
        Node::Operator { roles, .. } if roles.contains(OpRoles::ROLE_CLOSE) => {
            input[lhs.consumed + rhs.consumed]
        }
        _ => return None,
    };
    if let Some(rhs_replaced_with) = rhs.replaced_with {
        // lhs.replaced_with is definitely None
        lhs.replaced_with = Some(
            [open][..]
                .iter()
                .chain(&rhs_replaced_with[..])
                .chain(&[close])
                .copied()
                .collect(),
        );
    }
    lhs.consumed += rhs.consumed + 1;
    Some(lhs)
}

// LHS starts with a prefix operator
// \not x \and y
// ^^^^^^
fn enrich_prefix<'tmp, 'arena>(
    arena: &'arena Arena,
    input: &'tmp [&'arena Node<'arena>],
    depth: u32,
    unclosed: &mut Unclosed,
) -> Option<EnrichParseResult<'arena>> {
    if input.is_empty() || depth >= MAX_DEPTH {
        return None;
    }
    let mut lhs: EnrichParseResult<'arena> = EnrichParseResult {
        consumed: 0,
        replaced_with: None,
    };
    let ((), bp_r) = prefix_binding_power(input.get(lhs.consumed)?)?;
    lhs.consumed += 1;
    let rhs: EnrichParseResult<'arena> =
        enrich_formula(arena, &input[lhs.consumed..], bp_r, depth + 1, unclosed);
    if let Some(rhs_replaced_with) = rhs.replaced_with {
        // lhs.replaced_with is definitely None
        lhs.replaced_with = Some(
            input[..lhs.consumed]
                .iter()
                .chain(&rhs_replaced_with)
                .copied()
                .collect(),
        );
    }
    lhs.consumed += rhs.consumed;
    Some(lhs)
}

fn enrich_pseudo_operator<'tmp, 'arena>(
    arena: &'arena Arena,
    input: &'tmp [&'arena Node<'arena>],
    depth: u32,
    unclosed: &mut Unclosed,
) -> Option<EnrichParseResult<'arena>> {
    if let (
        identifier,
        Node::PseudoOp {
            name: _,
            left,
            right,
        },
    ) = rewrite_pseudo_operator(input.first()?, arena)?
    {
        // LHS starts with a prefix pseudo-operator
        // \sin x + y
        // ^^^^^^
        let mut lhs: EnrichParseResult<'arena> = EnrichParseResult {
            consumed: 1,
            replaced_with: None,
        };
        let rhs: EnrichParseResult<'arena> = if depth < MAX_DEPTH {
            enrich_formula(
                arena,
                &input[lhs.consumed..],
                PREFIX_BINDING_POWER_PSEUDO_OPERATOR.1,
                depth + FUNCTION_DEPTH,
                unclosed,
            )
        } else {
            EnrichParseResult {
                consumed: 0,
                replaced_with: None,
            }
        };
        let nodes = match rhs.replaced_with {
            Some(nodes) => nodes,
            None => input[lhs.consumed..][..rhs.consumed].to_vec(),
        };
        if nodes.iter().all(|node| matches!(node, Node::Space(..))) {
            // There is no argument (at most some spaces), so the pseudo-operator is rendered
            // as a plain identifier, with its spacing turned into explicit spaces.
            // Any spaces that follow are left for the caller.
            let mut replaced_with: Vec<&Node<'_>> = Vec::with_capacity(3);
            if let Some(left) = *left
                && left != MathSpacing::Zero
            {
                replaced_with.push(arena.push(Node::Space(Length::from(left))));
            }
            replaced_with.push(identifier);
            if let Some(right) = *right
                && right != MathSpacing::Zero
            {
                replaced_with.push(arena.push(Node::Space(Length::from(right))));
            }
            lhs.replaced_with = Some(replaced_with);
            return Some(lhs);
        }
        // Spaces at the start or end of the argument are placed outside of the argument's
        // `<mrow>`. Firefox ignores negative spaces (implemented as negative margins) at the
        // start or end of an `<mrow>`, which would break, e.g., `\sin\!x` or `\sin x\!y`.
        let (leading_spaces, argument, trailing_spaces) = split_off_spaces(&nodes);
        let argument = node_vec_to_node(arena, argument);
        let mut function_row = vec![
            identifier,
            arena.push(Node::Operator {
                op: FUNCTION_APPLICATION.as_op(),
                attrs: OpAttrs::empty(),
                roles: OpRoles::ROLE_INFIX,
                // ApplyFunction has zero spacing by default
                left: right.filter(|right| *right != MathSpacing::Zero),
                right: None,
                size: None,
            }),
        ];
        function_row.extend_from_slice(leading_spaces);
        function_row.push(argument);
        let mut replaced_with: Vec<&Node<'_>> = Vec::with_capacity(2 + trailing_spaces.len());
        // ApplyFunction has zero spacing by default
        if let Some(left) = *left
            && left != MathSpacing::Zero
        {
            replaced_with.push(arena.push(Node::Space(Length::from(left))));
        }
        replaced_with.push(arena.push(Node::Row {
            nodes: arena.push_slice(&function_row),
            attrs: RowAttrs::default(),
        }));
        replaced_with.extend_from_slice(trailing_spaces);
        lhs.replaced_with = Some(replaced_with);
        lhs.consumed += rhs.consumed;
        Some(lhs)
    } else {
        None
    }
}

const INFIX_BINDING_POWER_CLOSE: (u8, u8) = (0, 0);
const INFIX_BINDING_POWER: (u8, u8) = (1, 2);
// We pretend that there's an INVISIBLE_TIMES operator for parsing precedence,
// but we don't actually generate U+2062, because correctly generating it would
// require a lot more parsing logic. Even LaTeXML gets it wrong sometimes!
const INFIX_BINDING_POWER_INVISIBLE_TIMES: (u8, u8) = (3, 4);
const INFIX_BINDING_POWER_FUNCTION_APPLICATION: (u8, u8) = (5, 6);
const PREFIX_BINDING_POWER_PSEUDO_OPERATOR: ((), u8) = ((), 6);
const PREFIX_BINDING_POWER: ((), u8) = ((), 8);
const POSTFIX_BINDING_POWER: (u8, ()) = (9, ());

fn prefix_binding_power(node: &Node<'_>) -> Option<((), u8)> {
    Some(match operator(node)? {
        Node::Operator { roles, .. } if roles.contains(OpRoles::ROLE_PREFIX) => {
            PREFIX_BINDING_POWER
        }
        Node::PseudoOp {
            name: _,
            left: _,
            right: _,
        } => PREFIX_BINDING_POWER_PSEUDO_OPERATOR,
        _ => return None,
    })
}

fn postfix_binding_power(node: &Node<'_>) -> Option<(u8, ())> {
    Some(match operator(node)? {
        Node::Operator { roles, .. } if roles.contains(OpRoles::ROLE_POSTFIX) => {
            POSTFIX_BINDING_POWER
        }
        _ => return None,
    })
}

fn infix_binding_power(node: &Node<'_>) -> Option<(u8, u8)> {
    Some(match operator(node)? {
        Node::Operator { op, roles, .. } if roles.contains(OpRoles::ROLE_INFIX) => {
            match op.as_superchar().base_char() {
                '\u{2062}' => INFIX_BINDING_POWER_INVISIBLE_TIMES,
                '\u{2061}' => INFIX_BINDING_POWER_FUNCTION_APPLICATION,
                _ => INFIX_BINDING_POWER,
            }
        }
        Node::Operator { roles, .. } if roles.contains(OpRoles::ROLE_CLOSE) => {
            INFIX_BINDING_POWER_CLOSE
        }
        _ => return None,
    })
}

/// Splits the nodes into leading spaces, the rest, and trailing spaces.
///
/// If the nodes consist only of spaces, they are all treated as "the rest".
fn split_off_spaces<'a, 'arena>(
    nodes: &'a [&'arena Node<'arena>],
) -> (
    &'a [&'arena Node<'arena>],
    &'a [&'arena Node<'arena>],
    &'a [&'arena Node<'arena>],
) {
    let is_space = |node: &&Node<'_>| matches!(node, Node::Space(..));
    let Some(start) = nodes.iter().position(|node| !is_space(node)) else {
        return (&[], nodes, &[]);
    };
    let end = nodes
        .iter()
        .rposition(|node| !is_space(node))
        .map_or(start, |end| end + 1);
    (&nodes[..start], &nodes[start..end], &nodes[end..])
}

/// The identifier node for the name of a pseudo-operator like `\sin`.
pub(crate) fn operator_name_identifier(name: &str) -> Node<'_> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        // An empty name, as in `\operatorname{}`, has nothing to show.
        (None, _) => Node::Row {
            nodes: &[],
            attrs: RowAttrs::DEFAULT,
        },
        // Single-letter identifiers are italic by default, but operator names are upright.
        (Some(c), None) => Node::IdentifierChar(c.into(), LetterAttr::ForcedUpright),
        _ => Node::IdentifierStr(name),
    }
}

pub fn rewrite_pseudo_operator<'tmp, 'arena>(
    node: &'tmp Node<'arena>,
    arena: &'arena Arena,
) -> Option<(&'arena Node<'arena>, &'tmp Node<'arena>)> {
    let mut original = None;
    fn do_rewrite<'tmp, 'arena>(
        node: &'tmp Node<'arena>,
        arena: &'arena Arena,
        original: &mut Option<&'tmp Node<'arena>>,
        recursion: usize,
    ) -> Option<&'arena Node<'arena>> {
        if recursion >= 1000 {
            return None;
        }
        Some(arena.push(match node {
            Node::Sub { target, symbol } => Node::Sub {
                target: do_rewrite(target, arena, original, recursion + 1)?,
                symbol,
            },
            Node::Sup { target, symbol } => Node::Sup {
                target: do_rewrite(target, arena, original, recursion + 1)?,
                symbol,
            },
            Node::SubSup { target, sub, sup } => Node::SubSup {
                target: do_rewrite(target, arena, original, recursion + 1)?,
                sub,
                sup,
            },
            Node::Over { target, symbol } => Node::Over {
                target: do_rewrite(target, arena, original, recursion + 1)?,
                symbol,
            },
            Node::Under { target, symbol } => Node::Under {
                target: do_rewrite(target, arena, original, recursion + 1)?,
                symbol,
            },
            Node::UnderOver {
                target,
                over,
                under,
            } => Node::UnderOver {
                target: do_rewrite(target, arena, original, recursion + 1)?,
                over,
                under,
            },
            Node::PseudoOp { name, .. } => {
                *original = Some(node);
                operator_name_identifier(name)
            }
            _ => return None,
        }))
    }
    let rewritten = do_rewrite(node, arena, &mut original, 0)?;
    Some((rewritten, original?))
}

fn operator<'tmp, 'arena>(node: &'tmp Node<'arena>) -> Option<&'tmp Node<'arena>> {
    let node = base(node);
    if let Node::Operator { .. } = node {
        Some(node)
    } else {
        None
    }
}

/// Strips away scripts and limits from a node, returning the base node.
fn base<'tmp, 'arena>(mut node: &'tmp Node<'arena>) -> &'tmp Node<'arena> {
    let mut recursion = 0;
    while recursion < 1000 {
        node = match node {
            Node::Sub { target, .. }
            | Node::Sup { target, .. }
            | Node::SubSup { target, .. }
            | Node::Under { target, .. }
            | Node::Over { target, .. }
            | Node::UnderOver { target, .. } => target,
            _ => break,
        };
        recursion += 1;
    }
    node
}

#[test]
fn enrich_test() {
    const FN_OP: mathml_renderer::symbol::MathMLOperator = const { FUNCTION_APPLICATION.as_op() };
    const ADD_OP: mathml_renderer::symbol::MathMLOperator =
        const { mathml_renderer::symbol::PLUS_SIGN.as_op() };
    use std::assert_matches;
    let arena = Arena::default();
    // Basic tests
    assert_matches!(
        enrich_to_node(&arena, &[&Node::Number("1")][..], false),
        &Node::Number("1")
    );
    assert_matches!(
        enrich_to_node(&arena, &[][..], false),
        &Node::Row { nodes: &[], .. }
    );
    // Basic infix operator tests
    assert_matches!(
        enrich_to_node(
            &arena,
            &[
                &Node::Number("1"),
                &Node::Operator {
                    op: ADD_OP,
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    size: None,
                    left: None,
                    right: None,
                },
                &Node::Number("1"),
            ][..],
            false,
        ),
        &Node::Row {
            nodes: [
                Node::Number("1"),
                Node::Operator { op: ADD_OP, .. },
                Node::Number("1"),
            ],
            ..
        }
    );
    assert_matches!(
        enrich_to_node(
            &arena,
            &[
                &Node::Number("1"),
                &Node::Operator {
                    op: ADD_OP,
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    size: None,
                    left: None,
                    right: None,
                },
                &Node::Number("1"),
                &Node::Operator {
                    op: ADD_OP,
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    size: None,
                    left: None,
                    right: None,
                },
                &Node::IdentifierStr("x"),
            ][..],
            false,
        ),
        &Node::Row {
            nodes: [
                Node::Number("1"),
                Node::Operator { op: ADD_OP, .. },
                Node::Number("1"),
                Node::Operator { op: ADD_OP, .. },
                Node::IdentifierStr("x"),
            ],
            ..
        }
    );
    // Combining an infix op with \sin
    assert_matches!(
        enrich_to_node(
            &arena,
            &[
                &Node::PseudoOp {
                    left: Some(MathSpacing::Zero),
                    right: None,
                    name: "sin",
                },
                &Node::Number("1"),
                &Node::Operator {
                    op: const { mathml_renderer::symbol::PLUS_SIGN.as_op() },
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    size: None,
                    left: None,
                    right: None,
                },
                &Node::Number("1"),
            ][..],
            false,
        ),
        &Node::Row {
            nodes: [
                Node::Row {
                    nodes: [
                        Node::IdentifierStr("sin"),
                        Node::Operator { op: FN_OP, .. },
                        Node::Number("1"),
                    ],
                    ..
                },
                Node::Operator { op: ADD_OP, .. },
                Node::Number("1")
            ],
            ..
        }
    );
    // Invisible times combined with \sin
    assert_matches!(
        enrich_to_node(
            &arena,
            &[
                &Node::PseudoOp {
                    left: Some(MathSpacing::Zero),
                    right: None,
                    name: "sin",
                },
                &Node::Number("1"),
                &Node::IdentifierStr("x"),
            ][..],
            false,
        ),
        &Node::Row {
            nodes: [
                Node::Row {
                    nodes: [
                        Node::IdentifierStr("sin"),
                        Node::Operator { op: FN_OP, .. },
                        Node::Number("1"),
                    ],
                    ..
                },
                Node::IdentifierStr("x")
            ],
            ..
        }
    );
    // Invisible times combined with infix operator
    assert_matches!(
        enrich_to_node(
            &arena,
            &[
                &Node::Number("1"),
                &Node::Operator {
                    op: const { mathml_renderer::symbol::PLUS_SIGN.as_op() },
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    size: None,
                    left: None,
                    right: None,
                },
                &Node::Number("1"),
                &Node::IdentifierStr("x"),
                &Node::Operator {
                    op: const { mathml_renderer::symbol::PLUS_SIGN.as_op() },
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    size: None,
                    left: None,
                    right: None,
                },
                &Node::Number("1"),
            ][..],
            false,
        ),
        &Node::Row {
            nodes: [
                Node::Number("1"),
                Node::Operator { op: ADD_OP, .. },
                Node::Number("1"),
                Node::IdentifierStr("x"),
                Node::Operator { op: ADD_OP, .. },
                Node::Number("1"),
            ],
            ..
        }
    );
    // Invisible times chain
    assert_matches!(
        enrich_to_node(
            &arena,
            &[
                &Node::IdentifierStr("a"),
                &Node::Operator {
                    op: const { mathml_renderer::symbol::PLUS_SIGN.as_op() },
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    size: None,
                    left: None,
                    right: None,
                },
                &Node::IdentifierStr("b"),
                &Node::IdentifierStr("c"),
                &Node::IdentifierStr("d"),
                &Node::Operator {
                    op: const { mathml_renderer::symbol::PLUS_SIGN.as_op() },
                    attrs: OpAttrs::empty(),
                    roles: OpRoles::ROLE_INFIX,
                    size: None,
                    left: None,
                    right: None,
                },
                &Node::IdentifierStr("e"),
            ][..],
            false,
        ),
        &Node::Row {
            nodes: [
                Node::IdentifierStr("a"),
                Node::Operator { op: ADD_OP, .. },
                Node::IdentifierStr("b"),
                Node::IdentifierStr("c"),
                Node::IdentifierStr("d"),
                Node::Operator { op: ADD_OP, .. },
                Node::IdentifierStr("e"),
            ],
            ..
        }
    );
}
