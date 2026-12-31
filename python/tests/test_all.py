import inspect

from math_core import LatexError, LatexToMathML
from pytest import raises


def test_identifier():
    converter = LatexToMathML()
    assert (
        converter.convert_with_local_state("x", displaystyle=False)
        == "<math><mi>x</mi></math>"
    )
    assert (
        converter.convert_with_local_state("x", displaystyle=True)
        == '<math display="block"><mi>x</mi></math>'
    )


def test_exception():
    converter = LatexToMathML(pretty_print="never", fancy_error=False)
    with raises(LatexError, match=r"^0: Unknown command \"\\nonexistentcommand\"."):
        _ = converter.convert_with_local_state(
            r"\nonexistentcommand", displaystyle=False
        )
    with raises(LatexError, match=r"^6:.*argument"):
        _ = converter.convert_with_local_state(r"öäüßx^", displaystyle=False)

    with raises(ValueError):
        _ = LatexToMathML(pretty_print="sometimes")  # pyright: ignore[reportArgumentType]


def test_fancy_error():
    converter = LatexToMathML(fancy_error=True)
    with raises(LatexError) as exc_info:
        _ = converter.convert_with_local_state(
            r"\nonexistentcommand", displaystyle=False
        )
    msg = str(exc_info.value)
    assert r'Unknown command "\nonexistentcommand"' in msg
    assert r"\nonexistentcommand" in msg
    assert "input" in msg


def test_macros():
    converter = LatexToMathML(pretty_print="never", macros={"ab": "cd"})
    assert (
        converter.convert_with_local_state(r"\ab", displaystyle=False)
        == "<math><mi>c</mi><mi>d</mi></math>"
    )


def test_macros_error():
    with raises(LatexError, match=r"^macro0:0: Unknown command \"\\nonexistent\"."):
        _ = LatexToMathML(
            pretty_print="never", macros={"ab": r"\nonexistent"}, fancy_error=False
        )


def test_global_state():
    converter = LatexToMathML()
    output = converter.convert_with_global_state(
        r"\begin{align}x\end{align}", displaystyle=True
    )
    assert "(1)" in output
    output = converter.convert_with_global_state(
        r"\begin{align}y\end{align}", displaystyle=True
    )
    assert "(2)" in output

    converter.reset_global_state()
    output = converter.convert_with_global_state(
        r"\begin{align}z\end{align}", displaystyle=True
    )
    assert "(1)" in output


def test_signature():
    assert (
        str(inspect.signature(LatexToMathML.__init__)) == "(self, /, *args, **kwargs)"
    )
    converter = LatexToMathML()
    assert (
        str(inspect.signature(converter.convert_with_local_state))
        == "(latex, *, displaystyle)"
    )


def test_xml():
    converter = LatexToMathML(xml_namespace=True)
    assert (
        converter.convert_with_local_state("x", displaystyle=False)
        == '<math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math>'
    )


def test_continue_on_error():
    converter = LatexToMathML(continue_on_error=True)
    assert (
        converter.convert_with_local_state("\\asdf <b>", displaystyle=False)
        == r'<span class="math-core-error" title="0: Unknown command &quot;\asdf&quot;."><code>\asdf &lt;b&gt;</code></span>'
    )
    assert (
        converter.convert_with_local_state("\\begin{\"} '&", displaystyle=True)
        == '<p class="math-core-error" title="7: Disallowed character: \'&quot;\'."><code>\\begin{"} \'&amp;</code></p>'
    )


def test_annotation():
    converter = LatexToMathML(annotation=True, pretty_print="always")
    output = converter.convert_with_local_state("x", displaystyle=False)
    assert output == (
        "<math>\n"
        "    <semantics>\n"
        "        <mi>x</mi>\n"
        '        <annotation encoding="application/x-tex">x</annotation>\n'
        "    </semantics>\n"
        "</math>"
    )


def test_annotation_no_pretty_print():
    converter = LatexToMathML(annotation=True, pretty_print="never")
    output = converter.convert_with_local_state("x", displaystyle=False)
    assert (
        output
        == '<math><semantics><mi>x</mi><annotation encoding="application/x-tex">x</annotation></semantics></math>'
    )


def test_annotation_escaping():
    converter = LatexToMathML(annotation=True)
    latex = r"a < b \& c > d"
    output = converter.convert_with_local_state(latex, displaystyle=False)
    assert r"a &lt; b \&amp; c &gt; d</annotation>" in output


def test_ignore_unknown_commands():
    converter = LatexToMathML(ignore_unknown_commands=True)
    assert (
        converter.convert_with_local_state("\\asdf <b>", displaystyle=False)
        == r'<math><merror class="math-core-unknown-cmd"><mtext>\asdf</mtext></merror><mo>&lt;</mo><mi>b</mi><mo rspace="0">&gt;</mo></math>'
    )


def test_unreliable_rendering():
    converter = LatexToMathML(allow_unreliable_rendering=True)
    latex = r"\widetilde{xyz}"
    output = converter.convert_with_local_state(latex, displaystyle=False)
    assert (
        r'<math><mover accent="true"><mrow><mi>x</mi><mi>y</mi><mi>z</mi></mrow><mo stretchy="true">~</mo></mover></math>'
        == output
    )


def test_tags():
    equation = r"\begin{equation} x \end{equation}"
    plain = "x"

    converter = LatexToMathML()
    assert "<mtext>(1)</mtext>" in converter.convert_with_local_state(
        equation, displaystyle=True
    )
    assert converter.convert_with_local_state(plain, displaystyle=True) == (
        '<math display="block"><mi>x</mi></math>'
    )

    converter = LatexToMathML(tags="none")
    assert "<mtext>" not in converter.convert_with_local_state(
        equation, displaystyle=True
    )

    converter = LatexToMathML(tags="all")
    assert "<mtext>(1)</mtext>" in converter.convert_with_local_state(
        plain, displaystyle=True
    )
    assert converter.convert_with_local_state(plain, displaystyle=False) == (
        "<math><mi>x</mi></math>"
    )

    with raises(ValueError):
        _ = LatexToMathML(tags="some")  # pyright: ignore[reportArgumentType]


def test_unicode_substitution():
    converter = LatexToMathML(unicode_substitution="never")
    latex = r"y \coloneqq x"
    output = converter.convert_with_local_state(latex, displaystyle=False)
    assert (
        r'<math><mi>y</mi><mo lspace="0.2778em" rspace="0">∶</mo><mo lspace="0">=</mo><mi>x</mi></math>'
        == output
    )


def test_convert_all():
    converter = LatexToMathML()
    snippet1, snippet2 = converter.convert_all(
        [
            (r"\eqref{eq:a}", False),
            (r"\begin{align}x\label{eq:a}\end{align}", True),
        ]
    )
    assert "(1)" in snippet1
    assert "(1)" in snippet2


def test_convert_all_empty():
    converter = LatexToMathML()
    assert converter.convert_all([]) == []


def test_convert_all_error():
    converter = LatexToMathML(fancy_error=False)
    with raises(LatexError, match=r"^input1:0: Unknown command \"\\asdf\"."):
        _ = converter.convert_all([("x", False), (r"\asdf", False)])


def test_convert_all_fancy_error():
    converter = LatexToMathML()
    with raises(LatexError) as exc_info:
        _ = converter.convert_all([("x", False), (r"\asdf", False)])
    msg = str(exc_info.value)
    assert r'Unknown command "\asdf"' in msg
    assert "input1" in msg


def test_convert_all_continue_on_error():
    converter = LatexToMathML(continue_on_error=True)
    output = converter.convert_all([(r"\asdf", False), ("x", False)])
    assert output == [
        r'<span class="math-core-error" title="0: Unknown command &quot;\asdf&quot;."><code>\asdf</code></span>',
        "<math><mi>x</mi></math>",
    ]


def test_convert_all_invalid_input():
    converter = LatexToMathML()
    with raises(TypeError):
        _ = converter.convert_all([(42, False)])  # pyright: ignore[reportArgumentType]


def test_convert_all_leaves_global_state_alone():
    converter = LatexToMathML()
    output = converter.convert_with_global_state(
        r"\begin{align}x\end{align}", displaystyle=True
    )
    assert "(1)" in output

    (batch,) = converter.convert_all([(r"\begin{align}y\end{align}", True)])
    assert "(1)" in batch

    output = converter.convert_with_global_state(
        r"\begin{align}z\end{align}", displaystyle=True
    )
    assert "(2)" in output


def test_max_depth():
    latex = "{" * 40 + "x" + "}" * 40
    with raises(LatexError, match=r"Nesting depth limit exceeded \(64\)"):
        _ = LatexToMathML(fancy_error=False).convert_with_local_state(
            latex, displaystyle=False
        )

    converter = LatexToMathML(max_depth=100)
    assert "<mi>x</mi>" in converter.convert_with_local_state(latex, displaystyle=False)
