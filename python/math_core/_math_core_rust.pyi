from typing import Literal

class LatexToMathML:
    """Convert LaTeX to MathML Core."""
    def __init__(
        self,
        *,
        pretty_print: Literal["never", "always", "auto"] = "never",
        macros: dict[str, str] | None = None,
        xml_namespace: bool = False,
        continue_on_error: bool = False,
        ignore_unknown_commands: bool = False,
        annotation: bool = False,
        allow_unreliable_rendering: bool = False,
        global_group: bool = False,
        fancy_error: bool = True,
        unicode_substitution: Literal["never", "conventional"] = "conventional",
        max_expansions: int = 1000,
        max_depth: int = 64,
        id_prefix: str = "",
        tags: Literal["none", "ams", "all"] = "ams",
    ) -> None:
        r"""Create a LatexToMathML converter with the specified configuration.

        Args:
            pretty_print: A string indicating whether to pretty print the MathML output.
                Allowed values are:

                * "never": Never pretty print the MathML output.
                * "always": Always pretty print the MathML output.
                * "auto": Pretty print block equations, but not inline equations.

            macros: A dictionary of LaTeX macros to be used in the conversion. For
                example, ``{"d": r"\mathrm{d}"}`` will replace ``\d`` with
                ``\mathrm{d}`` in the LaTeX input.

            xml_namespace: A boolean indicating whether to include ``xmlns="..."``.

            continue_on_error: A boolean indicating whether to return an error for
                conversion errors. If conversion fails and this is ``True``, an HTML
                snippet describing the error will be returned, instead of returning
                ``LatexError``.

            ignore_unknown_commands: A boolean indicating whether to ignore unknown
                LaTeX commands. If ``True``, unknown commands will be displayed as red
                text and the conversion will continue, instead of returning an error.

            annotation: A boolean indicating whether to wrap the output in
                ``<semantics>`` tags with an ``<annotation>`` child containing the
                original LaTeX source.

            allow_unreliable_rendering: A boolean indicating whether to enable commands
                whose MathML Core output is rendered unreliably across browsers, such
                as ``\widetilde``, ``\widecheck`` and ``\utilde``. If ``False`` (the
                default), these commands are treated as unknown.

            global_group: A boolean indicating whether to run the conversion in the
                global group. If ``True``, commands defined at the top level with
                ``\newcommand`` (and related commands) stay defined for subsequent
                calls to ``convert_with_global_state``. If ``False`` (the default),
                such definitions are local to the snippet which contains them, which
                is what LaTeX does for constructs like ``\begin{equation}``.

            fancy_error: A boolean indicating whether to render errors as rich Ariadne
                reports. If ``True`` (the default), the ``LatexError`` message will
                contain a formatted diagnostic with source spans. If ``False``, a
                compact plain-text message is used instead.

            unicode_substitution: A string indicating whether to substitute certain
                character combinations with a single Unicode symbol. For example,
                ``\coloneqq`` can be rendered either as the dedicated symbol ``≔`` or
                as a combination of ``:`` and ``=``; the former is preferable in terms
                of semantics, while the latter is more faithful to the LaTeX output.
                Allowed values are:

                * "conventional": Substitute whenever the LaTeX package
                  ``unicode-math`` would substitute (the default).
                * "never": Never substitute.

            max_expansions: The number of custom command expansions allowed in one
                snippet. This limit exists because a macro may expand to itself,
                directly or indirectly, in which case the expansion would never end.

            max_depth: How deeply the parser may recurse in one snippet. This limit
                exists because deeply nested input would otherwise overflow the call
                stack. One level of nesting in the input takes up two or three levels
                of recursion, so the default allows for about 20 nested fractions.
                Setting this too high can crash the process on deeply nested input.

            id_prefix: Added to the beginning of every ``id`` and anchor reference.
                Use this to avoid conflicts when embedding the output.

            tags: A string indicating which equations get an equation number
                automatically, like the ``tags`` option of MathJax. A number set with
                ``\tag`` is always shown, and can be set in any block equation.
                Allowed values are:

                * "none": No equation is numbered automatically.
                * "ams": Number equations as AMSmath does: the environments
                  ``equation``, ``align``, ``gather`` and ``multline`` are numbered,
                  their starred variants are not (the default).
                * "all": Like "ams", but also number every block equation which
                  isn't one of these environments (starred or not), unless it
                  contains ``\notag``.
        """
    def convert_with_global_state(self, latex: str, *, displaystyle: bool) -> str:
        """Convert LaTeX to MathML with a global counter for equation numbering."""
    def convert_with_local_state(self, latex: str, *, displaystyle: bool) -> str:
        """Convert LaTeX to MathML with a local counter for equation numbering."""
    def convert_all(self, snippets: list[tuple[str, bool]]) -> list[str]:
        """Convert a collection of LaTeX snippets to MathML.

        In contrast to the other conversion methods, this one resolves *forward
        references* correctly, meaning that a snippet can refer to an equation which
        is only defined in a later snippet. This is why all snippets of a document
        have to be passed in at once.

        The conversion does not touch the global state; it uses a fresh state for the
        whole batch.

        Args:
            snippets: A list of ``(latex, displaystyle)`` pairs, where ``latex`` is the
                LaTeX code of the snippet and ``displaystyle`` indicates whether it is
                a block equation.

        Returns:
            The MathML for each snippet, in the order the snippets were given in.

        Raises:
            LatexError: If any snippet fails to convert, unless the converter was
                created with ``continue_on_error=True``, in which case an HTML snippet
                describing the error takes the place of that snippet's MathML.
        """
    def reset_global_state(self) -> None:
        """Reset the global equation counter for environments like ``align``."""

class LatexError(Exception):
    """Raised when a LaTeX conversion error occurs."""

class LockError(Exception):
    """Raised when a lock cannot be acquired."""
