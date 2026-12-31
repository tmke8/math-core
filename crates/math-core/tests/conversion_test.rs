use insta::assert_snapshot;
use math_core::{LatexToMathML, MathCoreConfig, MathDisplay, PrettyPrint};

#[test]
fn inline_equations() {
    let problems = [
        ("empty", r""),
        ("only_whitespace", r"  "),
        ("starts_with_whitespace", r"  x  "),
        ("newline", r"x\\y"),
        ("newline_before_binary_op", r"a\\-b"),
        ("newline_at_group_end", r"{x\\}"),
        ("newline_as_arg", r"\frac\\ab"),
        ("text", r"\text{hi}xx"),
        ("text_multi_space", r"\text{x   y}"),
        ("text_with_comment", "\\text{x %comment\n   y}"),
        (
            "text_with_comment_no_space_before",
            "\\text{x%comment\n   y}",
        ),
        ("text_no_braces", r"\text x"),
        ("text_no_braces_space_after", r"\text x y"),
        ("text_no_braces_more_space", r"\text    xx"),
        ("text_then_space", r"\text{x}~y"),
        ("text_nested", r"\text{ \text{a}}"),
        ("text_nested_it", r"\text{ \textit{a}}"),
        ("text_nested_it_braces", r"\text{ {\textit{a}b}c}"),
        ("text_nested_it_some_braces", r"\text{ {\textit a b}c}"),
        ("text_nested_space", r"\text{{\textit \; b}c}"),
        ("text_rq", r"\text{\rq}"),
        (
            "text_diacritics",
            r#"\text{\'{a} \~{a} \.{a} \H{a} \`{a} \={a} \"{a} \v{a} \^{a} \u{a} \r{a} \c{c}}"#,
        ),
        ("text_diacritics_no_braces", r#"\text{\'a \`a \"a \^a}"#),
        ("text_diacritics_multiple", r#"\text{\'{aa} \`{aa}}"#),
        ("text_spaces", r"\text{x\;x\:x\,x\>x\ x~x}"),
        ("text_with_escape_brace", r"\text{a\}b}"),
        ("text_with_weird_o", r"\text{x\o y}"),
        ("text_with_unsupported_math_symbol", r"\text{x ⇫ y}"),
        ("text_with_group", r"\text{x{y}z{}p{}}"),
        (
            "text_with_special_symbols",
            r#"\text{!"\#\$\%'()*+,-./:;=?@[]\_`|}"#,
        ),
        ("text_html_escape", r"\text{<\&>}"),
        ("text_greek_direct_input", r"\text{Γγ}"),
        ("textbackslash", r"\text{\textbackslash}"),
        (
            "text_only_symbol_commands",
            r"\text{\textasciicircum\textbar\textbardbl\textbraceleft\textbraceright\textdagger\textdaggerdbl\textdegree\textdollar\textellipsis\textemdash\textendash\textquotedblleft\textquotedblright\textquoteleft\textquoteright\textregistered\textsterling\textunderscore\textgreater\textless}",
        ),
        ("pilcrow_and_section", r"\P\S\sect\text{\P\S\sect}"),
        ("textit", r"\textit{x}"),
        ("text_size", r"\text{x\huge y \textit{x} {\large z}}"),
        (
            "text_size_group_close_multiple",
            r"\text{{\large x \huge y} z}",
        ),
        (
            "text_size_nested_style_scope",
            r"\text{\textit{a \large b} c}",
        ),
        ("text_size_no_braces", r"\text\large x"),
        ("text_size_as_style_argument", r"\text{a\textit\large b}"),
        (
            "textit_and_textbf",
            r"\textit{a\textbf{b}}, \textbf{c\textit{d}}",
        ),
        ("nested_emph", r"\emph{a\emph{b}c}"),
        (
            "text_size_all",
            r"\text{\tiny a\sixptsize b\scriptsize c\footnotesize d\small e\normalsize f\large g\Large h\LARGE i\huge j\Huge k}",
        ),
        ("textbf_size", r"\textbf{a \small b}"),
        ("emph", r"\text{\emph{x}y}"),
        ("textbf", r"\textbf{x}"),
        ("textbf_with_digit", r"\textbf{1234}"),
        ("textbf_with_digit_dot", r"\textbf{1234.}"),
        ("textbf_with_digit_decimal", r"\textbf{1234.5}"),
        ("texttt", r"\texttt{x}"),
        ("mathtt", r"\mathtt{x}"),
        ("mathtt_with_digit", r"\mathtt2"),
        ("mathbf_with_digit", r"\mathbf{1234}"),
        ("mathbf_with_digit_dot", r"\mathbf{1234.}"),
        ("mathbf_with_digit_decimal", r"\mathbf{1234.5}"),
        ("bf", r"{\bf x}"),
        ("bf_subscript", r"{\bf_2 x}"),
        ("bf_x_subscript", r"{x\bf_2 x}"),
        ("bf_spacing", r"{x+\bf x}{x\bf + x}{x+\bf)}"),
        ("nested_style_combinations", r"\mathtt{x{\it ab\bf asbc}x}"),
        ("integer", r"0"),
        ("rational_number", r"3.14"),
        ("long_number", r"3{,}453{,}435.3453"),
        ("number_with_dot", r"4.x"),
        ("long_sub_super", r"x_{92}^{31415}"),
        ("single_variable", r"x"),
        ("greek_letter", r"\alpha"),
        ("greek_letters", r"\phi/\varphi"),
        (
            "greek_letter_tf",
            r"\Gamma\varGamma\boldsymbol{\Gamma\varGamma}",
        ),
        ("greek_letter_boldsymbol", r"\boldsymbol{\alpha}"),
        ("simple_expression", r"x = 3+\alpha"),
        ("sine_function", r"\sin x"),
        ("sine_function_parens", r"\sin(x)"),
        ("sine_function_stretch_parens", r"\sin\left(x\right)"),
        ("sine_function_sqbrackets", r"\sin[x]"),
        ("sine_function_brackets", r"\sin\{x\}"),
        ("sine_sine", r"\sin\sin x"),
        ("sine_at_group_start", r"x{\sin x}"),
        ("sine_at_group_end", r"{x\sin}x"),
        ("sine_alone_in_group", r"x{\sin}y"),
        ("sine_alone_in_group_with_sub", r"x{\sin}_1 y"),
        ("sine_in_mathrm_no_brackets", r"x\mathrm\sin y"),
        ("sine_in_mathrm", r"x\mathrm{\sin}y"),
        ("sine_at_left", r"x\left(\sin x\right)"),
        ("sine_at_right", r"x\left(x\sin \right)x"),
        ("sine_after_middle", r"\left(a\middle|\sin x\right)"),
        ("sine_after_color", r"x\color{red}\sin y"),
        ("sine_in_textcolor", r"\textcolor{red}{\sin}x"),
        ("sine_after_scriptstyle", r"x\scriptstyle\sin y"),
        ("sine_followed_by_punctuation", r"\sin ; x, \cos x; y"),
        ("sine_negative_space", r"\sin\!x"),
        ("sine_negative_space_after_argument", r"\sin x\!y"),
        ("lim_displaystyle", r"\displaystyle\lim_{n\to\infty} a_n"),
        (
            "lim_in_underbrace_label",
            r"\displaystyle\underbrace{x}_{\lim_n y}",
        ),
        ("sine_with_displaylimits", r"\sin\displaylimits_0^1"),
        (
            "sine_mixed_limits",
            r"\sin\nolimits_0\displaylimits^1\limits",
        ),
        (
            "sine_mixed_limits_2",
            r"\sin\nolimits_0\limits^1\displaylimits",
        ),
        (
            "sine_mixed_limits_3",
            r"\sin\displaylimits_0\limits^1\nolimits",
        ),
        ("square_root", r"\sqrt 2"),
        ("square_root_without_space", r"\sqrt12"),
        ("square_root_with_space", r"\sqrt 12"),
        ("square_root_subscript", r"\sqrt x_1"),
        ("complex_square_root", r"\sqrt{x+2}"),
        ("cube_root", r"\sqrt[3]{x}"),
        ("simple_fraction", r"\frac{1}{2}"),
        ("fraction_without_space", r"\frac12"),
        ("fraction_with_space", r"\frac 12"),
        ("slightly_more_complex_fraction", r"\frac{12}{5}"),
        ("over", r"{\log x + a^n - \sin(\theta+\eta) \over x}"),
        ("over_with_binop_denominator", r"{a+b \over c+d}"),
        (
            "infix_fractions",
            r"{a\atop b}, {a\choose b}, {a\brace b}, {a\brack b}",
        ),
        ("superscript", r"x^2"),
        ("sub_superscript", r"x^2_3"),
        ("super_subscript", r"x_3^2"),
        ("double_subscript", r"g_{\mu\nu}"),
        ("subscript_relation", r"g_{1=1}"),
        ("simple_accent", r"\dot{x}"),
        ("operator_name", r"\operatorname{sn} x"),
        ("operator_name_with_spaces", r"\operatorname{ hel lo }"),
        ("operator_name_with_single_char", r"\operatorname{a}"),
        (
            "operator_name_with_single_char_and_argument",
            r"\operatorname{a} x",
        ),
        ("operator_name_with_space_cmd", r"\operatorname{arg\,max}"),
        (
            "operator_name_with_text",
            r"\operatorname{\text{ab}c\textit{de}f}",
        ),
        ("operator_name_star_with_sub", r"\operatorname*{max}_x"),
        ("operator_name_with_sub", r"\operatorname{max}_x"),
        (
            "operator_name_star_with_limits",
            r"\operatorname*{max}\limits_x",
        ),
        ("operator_name_with_limits", r"\operatorname{max}\limits_x"),
        (
            "operator_name_star_with_nolimits",
            r"\operatorname*{max}\nolimits_x",
        ),
        (
            "operator_name_with_displaylimits",
            r"\operatorname{max}\displaylimits_x^y",
        ),
        ("star_after_command", r"\leq* x"),
        ("simple_binomial_coefficient", r"\binom12"),
        ("stretchy_parentheses", r"\left( x \right)"),
        ("stretchy_one-sided_parenthesis", r"\left( x \right."),
        (
            "stretchy_force",
            r"\left\lmoustache \frac{x}{y} \right\rmoustache",
        ),
        ("simple_integral", r"\int dx"),
        ("contour_integral", r"\oint_C dz"),
        ("simple_overset", r"\overset{n}{X}"),
        ("integral_with_bounds", r"\int_0^1 dx"),
        ("integral_with_lower_bound", r"\int_0 dx"),
        ("integral_with_upper_bound", r"\int^1 dx"),
        ("integral_with_reversed_bounds", r"\int^1_0 dx"),
        ("integral_with_complex_bound", r"\int_{0+1}^\infty"),
        ("integral_with_limits", r"\int\limits_0^1 dx"),
        ("integral_with_lower_limit", r"\int\limits_0 dx"),
        ("integral_with_upper_limit", r"\int\limits^1 dx"),
        ("integral_with_reversed_limits", r"\int\limits^1_0 dx"),
        ("integral_pointless_limits", r"\int\limits dx"),
        ("integral_with_limits_in_weird_spot", r"\int_0^1\limits dx"),
        (
            "integral_with_limits_in_weird_spot_2",
            r"\int_0\limits^1 dx",
        ),
        (
            "integral_with_limits_in_weird_spot_3",
            r"\int'''\limits_3 dx",
        ),
        (
            "integral_with_limits_in_weird_spot_4",
            r"\int_3\limits''' dx",
        ),
        (
            "integral_with_limits_in_weird_spots",
            r"\int\limits\limits\limits\limits_0\limits\limits\limits^1\limits\limits\limits dx",
        ),
        ("integral_with_nolimits", r"\int\nolimits_0^1 dx"),
        ("integral_with_displaylimits", r"\int\displaylimits_0^1 dx"),
        (
            "integral_mixed_limits",
            r"\int\nolimits_0\displaylimits^1\limits dx",
        ),
        (
            "integral_mixed_limits_2",
            r"\int\nolimits_0\limits^1\displaylimits dx",
        ),
        (
            "integral_mixed_limits_3",
            r"\int\displaylimits_0\limits^1\nolimits dx",
        ),
        ("max_with_limits", r"\max\limits_x y"),
        ("max_with_sup_limits", r"\max\limits^x"),
        ("max_with_relation", r"\max_{x\in X}"),
        ("max_with_displaylimits", r"\max\displaylimits_0^1"),
        (
            "max_mixed_limits",
            r"\max\nolimits_0\displaylimits^1\limits",
        ),
        (
            "max_mixed_limits_2",
            r"\max\nolimits_0\limits^1\displaylimits",
        ),
        (
            "max_mixed_limits_3",
            r"\max\displaylimits_0\limits^1\nolimits",
        ),
        ("log_with_limits", r"\log\limits_x"),
        ("log_with_subscript", r"\log_x"),
        ("bold_font", r"\bm{x}"),
        ("black_board_font", r"\mathbb{R}"),
        ("sum_with_special_symbol", r"\sum_{i = 0}^∞ i"),
        (
            "unicode_partial",
            r"\frac{∂f}{∂x} = \frac{\partial f}{\partial x}",
        ),
        ("unicode_nabla", r"∇^2 f = \nabla^2 f"),
        ("unicode_nabla_in_mathbf", r"\mathbf{∇}"),
        ("unicode_cdots", r"x_1 + ⋯ + x_n"),
        ("sum_with_limit", r"\sum\limits_{i=1}^N"),
        ("sum_pointless_limits", r"\sum\limits n"),
        ("integral_with_nolimits", r"\int\nolimits_0^1 dx"),
        ("sum_with_displaylimits", r"\sum\displaylimits_0^1"),
        (
            "sum_mixed_limits",
            r"\sum\nolimits_0\displaylimits^1\limits",
        ),
        (
            "sum_mixed_limits_2",
            r"\sum\nolimits_0\limits^1\displaylimits",
        ),
        (
            "sum_mixed_limits_3",
            r"\sum\displaylimits_0\limits^1\nolimits",
        ),
        ("sum_log", r"\sum\log n"),
        ("product", r"\prod_n n"),
        ("underscore", r"x\ y"),
        ("stretchy_brace", r"\left\{ x  ( x + 2 ) \right\}"),
        ("stretchy_bracket", r"\left[ x  ( x + 2 ) \right]"),
        (
            "stretchy_pretend",
            r"\left\ulcorner \frac{x}{y} \right\lrcorner",
        ),
        ("matrix", r"\begin{pmatrix} x \\ y \end{pmatrix}"),
        ("notag_in_the_wild", r#"(\notag + 1)"#),
        ("undefined_label", r#"\eqref{a}"#),
        (
            "text_transforms",
            r#"{fi}\ \mathit{fi}\ \mathrm{fi}\ \texttt{fi}"#,
        ),
        ("colon_fusion", r"a := 2 \land b :\equiv 3"),
        ("double_colon", r"a :: b"),
        ("begingroup_endgroup", r"x^\begingroup ab\endgroup"),
        ("lparen_rparen", r"\lparen x \rparen"),
        ("colon_first_group", r"x{:x}"),
        ("colon_last_group", r"{x:}x"),
        ("colon_alone_group", r"x{:}x"),
        ("colon_sqrt", r"\sqrt :"),
        ("colon_subscript", r"x_{x:x}"),
        (
            "colon_command",
            r"f\colon A \to B,\quad a = \colon b,\quad x_{f\colon A}",
        ),
        ("colon_command_after_function", r"\sin\colon x"),
        (
            "cases",
            r"f(x):=\begin{cases}0 &\text{if } x \geq 0 \\ \frac{1 + 1}{2} &\text{otherwise.}\end{cases}",
        ),
        (
            "rcases",
            r"\begin{rcases}0 &\text{if } x \geq 0 \\ \frac{1 + 1}{2} &\text{otherwise.}\end{rcases} \Rightarrow \cdots",
        ),
        (
            "dcases",
            r"f(x):=\begin{dcases}0 &\text{if } x \geq 0 \\ \frac{1 + 1}{2} &\text{otherwise.}\end{dcases}",
        ),
        (
            "drcases",
            r"\begin{drcases}0 &\text{if } x \geq 0 \\ \frac{1 + 1}{2} &\text{otherwise.}\end{drcases} \Rightarrow \cdots",
        ),
        ("mathstrut", r"\mathstrut"),
        ("phantom", r"\sqrt{\phantom{x}y}"),
        ("hphantom", r"\sqrt{\hphantom{x}y}"),
        ("vphantom", r"\sqrt{\vphantom{x}y}"),
        ("greater_than", r"x > y"),
        ("text_transform_sup", r"\mathbb{N} \cup \mathbb{N}^+"),
        ("overbrace", r"\overbrace{a+b+c}^{d}"),
        ("underbrace", r"\underbrace{a+b+c}_{d}"),
        ("underleftarrow", r"\underleftarrow{a+b+c}_{d}"),
        ("underleftrightarrow", r"\underleftrightarrow{a+b+c}_{d}"),
        ("underrightarrow", r"\underrightarrow{a+b+c}_{d}"),
        (
            "over_commands",
            r"\overgroup{AB}, \overleftharpoon{AB}, \overleftrightarrow{AB}, \Overrightarrow{AB}, \overrightharpoon{ac}",
        ),
        ("undergroup", r"\undergroup{AB}"),
        ("underbar", r"\underbar{AB}"),
        ("prod", r"\prod_i \prod^n \prod^n_i \prod_i^n"),
        (
            "scriptstyle",
            r"\sum_{\genfrac{}{}{0pt}{}{\scriptstyle 0 \le i \le m}{\scriptstyle 0 < j < n}} P(i, j)",
        ),
        ("scriptstyle_relation", r"{\scriptstyle 1=1}"),
        ("cramped", r"\cramped{{x^2}^2}\ {x^2}^2"),
        ("cramped_2", r"\cramped[]{\frac{2}{4}}"),
        (
            "cramped_displaystyle",
            r"\cramped[\displaystyle]{{x^2}^2}\ {x^2}^2",
        ),
        (
            "cramped_textstyle",
            r"{x^2}^2\ \cramped[ \textstyle]{{x^2}^2}",
        ),
        (
            "cramped_scriptstyle",
            r"{x^2}^2\ \cramped[\scriptstyle ]{{x^2}^2}\ {x^2}^2",
        ),
        (
            "cramped_scriptscriptstyle",
            r"\cramped[ \scriptscriptstyle ]{{x^2}^2}",
        ),
        ("genfrac", r"\genfrac(]{0pt}{2}{a+b}{c+d}"),
        ("genfrac_1pt", r"\genfrac(]{1pt}{2}{a+b}{c+d}"),
        (
            "genfrac_1pt_with_space",
            r"\genfrac(]{  1pt     }{2}{a+b}{c+d}",
        ),
        (
            "genfrac_1pt_with_interargument_space",
            r"\genfrac(]   {1pt}{2}{a+b}{c+d}",
        ),
        ("genfrac_0.4pt", r"\genfrac(]{0.4pt}{2}{a+b}{c+d}"),
        ("genfrac_0.4ex", r"\genfrac(]{0.4ex}{2}{a+b}{c+d}"),
        ("genfrac_4em", r"\genfrac(]{4em}2{a+b}{c+d}"),
        ("not_subset", r"\not\subset"),
        ("not_less_than", r"\not\lt"),
        ("not_less_than_symbol", r"\not< x"),
        ("not_equal", r"\not="),
        ("not_exists", r"\not\exists"),
        ("mathrm_with_superscript", r"\mathrm{x}^2"),
        ("mathrm_with_sin", r"\mathrm{x\sin}"),
        ("mathrm_with_sin2", r"\mathrm{\sin x}"),
        ("mathrm_no_brackets", r"\mathrm x"),
        ("mathit_no_brackets", r"\mathit x"),
        ("mathbb_no_brackets", r"\mathbb N"),
        ("mathit_of_max", r"\mathit{ab \max \alpha\beta}"),
        ("mathit_of_operatorname", r"\mathit{a\operatorname{bc}d}"),
        (
            "mathit_of_operatorname_single",
            r"\mathit{\operatorname{a}}",
        ),
        ("nested_transform", r"\mathit{\mathbf{a}b}"),
        ("mathrm_nested", r"\mathit{\mathrm{a}b}"),
        ("mathrm_nested2", r"\mathrm{\mathit{a}b}"),
        ("mathrm_nested3", r"\mathrm{ab\mathit{cd}ef}"),
        ("mathrm_nested4", r"\mathit{\mathrm{a}}"),
        ("mathrm_multiletter", r"\mathrm{abc}"),
        ("mathrm_with_quotes", r#"\mathrm{`a"}"#),
        (
            "complicated_operatorname",
            r"\operatorname {{\pi} o \pounds a}",
        ),
        ("operatorname_with_other_operator", r"x\operatorname{\max}"),
        (
            "continued_fraction",
            r"a_0 + \cfrac{1}{a_1 + \cfrac{1}{a_2 + \cfrac{1}{a_3 + \cfrac{1}{a_4}}}}",
        ),
        ("standalone_underscore", "_2F_3"),
        ("really_standalone_underscore", "_2"),
        ("standalone_superscript", "^2F_3"),
        ("really_standalone_superscript", "^2"),
        ("prime", r"f'"),
        ("double_prime", r"f''"),
        ("triple_prime", r"f'''"),
        ("quadruple_prime", r"f''''"),
        ("quintuple_prime", r"f'''''"),
        ("prime_alone", "'"),
        ("prime_and_super", r"f'^2"),
        ("sub_prime_super", r"f_3'^2"),
        ("double_prime_and_super", r"f''^2"),
        ("double_prime_and_super_sub", r"f''^2_3"),
        ("sum_prime", r"\sum'"),
        ("int_prime", r"\int'"),
        ("vec_prime", r"\vec{x}'"),
        ("standalone_everything", "'''^a_b"),
        ("overset_spacing", r"x\overset{!}{=}x"),
        ("overset_with_prime", r"\overset{!}{=}'x"),
        ("overset_prime", r"\overset{'}{=}x"),
        ("overset_real_prime", r"\overset{\prime}{=}x"),
        ("overset_plus", r"\overset{!}{+}"),
        ("overset_implies", r"\overset{\implies}{xxxxxxx}"),
        ("overset_with_left_right", r"\overset{!}{\left(x+\right)}"),
        ("exclamation_mark_spacing", r"x=!=x"),
        ("int_limit_prime", r"\int\limits'"),
        ("prime_command", r"f^\prime"),
        ("prime_command_braces", r"f^{\prime}"),
        ("transform_group", r"\mathit{a{bc}d}"),
        ("nabla_in_mathbf", r"\mathbf{\nabla} + \nabla"),
        ("mathbf_greek", r"\mathbf{\Gamma\gamma\varGamma}"),
        (
            "mathbf_class0_symbols",
            r"\mathbf{\partial\nabla\infty\ell}",
        ),
        ("mathbf_letter_run_with_greek", r"\mathbf{a\alpha b}"),
        ("mathrm_greek", r"\mathrm{\mu\Gamma}"),
        ("mathit_greek", r"\mathit{\Gamma\gamma}"),
        ("boldsymbol_nabla_partial", r"\boldsymbol{\nabla\partial} f"),
        ("bm_nabla_with_sup", r"\bm{\nabla}^2 f"),
        (
            "boldsymbol_slashed_partial",
            r"\boldsymbol{\slashed\partial}",
        ),
        ("unicode_greek_in_mathbf", r"\mathbf{αΓ}"),
        ("unicode_greek_capital", r"Α"),
        ("unicode_greek_capital_in_mathrm", r"\mathrm{Α}"),
        ("unicode_greek_capital_run_in_mathrm", r"\mathrm{ΑΒx}"),
        ("unicode_greek_capital_in_boldsymbol", r"\boldsymbol{Α}"),
        ("unicode_greek_small_in_mathrm", r"\mathrm{α}"),
        ("unicode_greek_variants_in_mathrm", r"\mathrm{ϴϵϒ}"),
        ("pseudo_operator_nabla", r"\sin\nabla f"),
        ("pseudo_operator_partial_sub", r"\max\partial_x f"),
        (
            "pseudo_operator_boldsymbol_nabla",
            r"\sin\boldsymbol{\nabla} f",
        ),
        ("pseudo_operator_nabla_after_arg", r"\sin x\nabla y"),
        (
            "pseudo_operator_in_table_cells",
            r"\begin{pmatrix}\sin & \sin x \\ \lim_n a_n & \max\end{pmatrix}",
        ),
        (
            "pseudo_operator_in_aligned_cells",
            r"\begin{aligned}\sin a & \sin b & \sin c & \sin d\end{aligned}",
        ),
        ("mathcal_vs_mathscr", r"\mathcal{A}, \mathscr{A}"),
        ("mathcal_vs_mathscr_single", r"\mathcal A, \mathscr A"),
        ("mathcal_vs_mathscr_multi", r"\mathcal{AB}, \mathscr{AB}"),
        ("vertical_line", r"P(x|y)"),
        ("lvert_and_rvert", r"x + \lvert + y + \rvert + z"),
        ("lVert_and_rVert2", r"x + \lVert + y + \rVert + z"),
        ("mid", r"P(x\mid y)"),
        ("special_symbols", r"\%\$\#"),
        ("lbrack_instead_of_bracket", r"\sqrt\lbrack 4]{2}"),
        ("middle_vert", r"\left(\frac12\middle|\frac12\right)"),
        (
            "middle_uparrow",
            r"\left(\frac12\middle\uparrow\frac12\right)",
        ),
        ("middle_bracket", r"\left(\frac12\middle]\frac12\right)"),
        ("middle_equality", r"\left(=\middle|=\right)"),
        ("left_right_different_stretch", r"\left/\frac12\right)"),
        ("double_struck_cmds", r"\N\R\Z"),
        ("xrightarrow", r"\xrightarrow{x}"),
        ("xrightarrow_character_class", r"x+\xrightarrow{x}=y"),
        ("xrightarrow_with_under", r"\xrightarrow[a]{b}"),
        ("xleftarrow_with_under", r"\xleftarrow[a]{b}"),
        ("xLeftarrow", r"\xLeftarrow{x}"),
        ("xhookleftarrow", r"\xhookleftarrow{x}"),
        ("xhookrightarrow", r"\xhookrightarrow{x}"),
        ("xleftharpoondown", r"\xleftharpoondown{x}"),
        ("xleftharpoonup", r"\xleftharpoonup{x}"),
        ("xleftrightarrow", r"\xleftrightarrow{x}"),
        ("xleftrightharpoons", r"\xleftrightharpoons{x}"),
        ("xlongequal", r"\xlongequal{x}"),
        ("xmapsto", r"\xmapsto{x}"),
        ("xrightharpoondown", r"\xrightharpoondown{x}"),
        ("xrightharpoonup", r"\xrightharpoonup{x}"),
        ("xrightleftharpoons", r"\xrightleftharpoons{x}"),
        ("xtofrom", r"\xtofrom{x}"),
        ("xtwoheadleftarrow", r"\xtwoheadleftarrow{x}"),
        ("xtwoheadrightarrow", r"\xtwoheadrightarrow{x}"),
        ("slashed", r"\slashed{\partial}"),
        ("plus_after_equal", r"x = +4"),
        ("plus_after_equal_with_space", r"x =\, +4"),
        ("plus_after_bigl", r"\bigl)+ x"),
        ("plus_after_bigr", r"\bigr(+ x"),
        ("plus_after_open_paren", r"(+x)"),
        ("plus_before_open_paren", r"x+(x)"),
        ("plus_after_closing_paren", r"(x)+x"),
        ("plus_before_closing_paren", r"(x+)"),
        ("equal_after_plus", r"x+ = 4"),
        ("equal_after_plus_and_space", r"x+ \,= 4"),
        ("plus_in_braces", r"4{+}4"),
        ("plus_before_punctuation", r"4+,"),
        ("plus_before_eof", r"4+"),
        ("plus_at_group_end", r"{4+}x"),
        ("equal_at_group_begin", r"x{=x}"),
        ("equal_at_group_end", r"{x=}x"),
        ("equal_at_start_of_pseudo_row", r"x \displaystyle = x"),
        ("equal_at_start_of_pseudo_row_punct", r", \displaystyle = x"),
        ("equal_before_right", r"\left(x=\right)x"),
        ("left_right_inner", r"x\left(\frac12\right)x"),
        ("left_right_inner_at_boundaries", r"\left(x\right)"),
        ("left_right_inner_after_open", r"(\left(x\right))"),
        ("left_right_inner_relation", r"a=\left(x\right)=b"),
        ("left_right_inner_punctuation", r"\left(x\right),y"),
        ("left_right_inner_adjacent", r"\left(x\right)\left(y\right)"),
        ("left_right_inner_missing_delims", r"x\left.y\right.z"),
        ("left_right_inner_sup", r"\left(x\right)^2y"),
        ("left_right_inner_sup_at_end", r"x\left(y\right)^2"),
        ("left_right_inner_in_script", r"x^{a\left(y\right)b}"),
        ("pmatrix_inner", r"x\begin{pmatrix}a\end{pmatrix}x"),
        ("bmatrix_inner_sup", r"\begin{bmatrix}a\end{bmatrix}^T x"),
        (
            "vmatrix_inner_adjacent",
            r"\begin{vmatrix}a\end{vmatrix}\begin{vmatrix}b\end{vmatrix}",
        ),
        ("cases_inner", r"x\begin{cases}a\end{cases}"),
        ("rcases_inner", r"\begin{rcases}a\end{rcases}x"),
        (
            "mathinner_adjacent",
            r"\mathinner{a}\mathinner{b}\cdots\cdots",
        ),
        ("sqrt_equal_three", r"\sqrt{=3}"),
        ("equal_squared", r"==^2 x"),
        ("equal_vectored", r"=\vec{=}x"),
        ("accent_unbraced_plus", r"\hat+"),
        ("boxed_unbraced_equal", r"\boxed="),
        ("boxed_unbraced_pseudo_op", r"\boxed\sin"),
        ("sup_unbraced_pseudo_op", r"x^\sin"),
        ("frac_unbraced_pseudo_ops", r"\frac\sin\cos"),
        ("accent_unbraced_pseudo_op", r"\hat\sin"),
        ("sup_unbraced_operatorname", r"x^\operatorname{sin}"),
        ("operatorname_empty", r"\operatorname{}x"),
        ("boxed_unbraced_mathop", r"\boxed\mathop{x}"),
        ("overbrace_unbraced_equal", r"\overbrace="),
        ("mathbf_unbraced_plus", r"a\mathbf+b"),
        ("sqrt_sum", r"\sqrt\sum"),
        ("sqrt_log_braces", r"\sqrt{\log}"),
        ("root_op", r"\sqrt[+]{x}"),
        ("root_log", r"\sqrt[\log]{x}"),
        ("log_in_big", r"\bigl(\log\bigr) + \big(\log\big)"),
        ("bigl_pipe", r"\bigl| x \bigr|"),
        ("big_pipe", r"\big| x \big|"),
        ("bigl_double_pipe", r"\bigl\| x \bigr\|"),
        ("bigm_pipe", r"2+\bigm|)"),
        ("bigm_close_paren", r"2+\bigm()"),
        ("bigm_uparrow", r"x\bigm\uparrow x"),
        ("bigm_slash", r"x\bigm/ x"),
        ("plus_after_sum", r"\sum + 4"),
        ("plus_before_sum", r"4 + \sum"),
        ("plus_after_equal_subscript", r"x =_+4"),
        ("plus_after_equal_subscript2", r"x =_2 +4"),
        ("plus_after_equal_subscript3", r"x =_{2} + 4"),
        ("plus_subscript_before_closing_paren", r"x+_2)"),
        ("plus_superscript_before_closing_paren", r"x+^2)"),
        ("plus_subsup_before_closing_paren", r"x+_{2}^{3})"),
        (
            "plus_command_subscript_before_closing_paren",
            r"x+_\mathrm{a})",
        ),
        ("plus_frac_subscript_before_closing_paren", r"x+_\frac12)"),
        ("plus_prime_before_closing_paren", r"x+')"),
        ("plus_subscript_before_letter", r"x+_2 y"),
        ("plus_subscript_before_eof", r"x+_2"),
        ("plus_subscript_at_group_end", r"{x+_2}y"),
        ("equal_subscript_before_closing_paren", r"(x=_2)"),
        ("mathbin_subscript_before_closing_paren", r"x\mathbin{+}_2)"),
        (
            "mathbin_bare_subscript_before_closing_paren",
            r"x\mathbin+_2)",
        ),
        ("not_equal_subscript_before_closing_paren", r"(x\not=_2)"),
        ("bigm_subscript_before_closing_paren", r"x\bigm|_2)"),
        ("bigm_subscript_before_letter", r"x\bigm|_2 y"),
        (
            "xarrow_subscript_before_closing_paren",
            r"x\xrightarrow{a}_2)",
        ),
        ("xarrow_subscript_before_letter", r"x\xrightarrow{a}_2 y"),
        (
            "overset_plus_subscript_before_closing_paren",
            r"x\overset{a}+_2)",
        ),
        ("overset_plus_subscript_before_letter", r"x\overset{a}+_2 y"),
        ("overset_mathrel_target", r"x \overset{a}{\mathrel{x}} x"),
        ("overset_xarrow_target", r"x \overset{a}{\xrightarrow{b}} x"),
        (
            "mathrel_overset_plus_subscript",
            r"x\mathrel{\overset{a}+}_2 y",
        ),
        ("mathrel_not_equal_subscript", r"(x\mathrel{\not=}_2)"),
        ("mathrel_letter_subsup", r"a \mathrel{x}_1^2 b"),
        ("mathop_letter_subsup", r"a \mathop{x}_1^2 b"),
        ("mathbin_letter_subsup", r"a \mathbin{x}_1^2 b"),
        ("mathpunct_letter_subsup", r"a \mathpunct{x}_1^2 b"),
        ("mathinner_letter_subsup", r"a \mathinner{x}_1^2 b"),
        (
            "underset_equal_subscript_before_closing_paren",
            r"(x\underset{a}=_2)",
        ),
        ("comma_subscript_before_eof", r"x,_2"),
        ("many_plus", r"4++++4"),
        ("sin_plus_cos", r"\sin + \cos"),
        ("equal_equal", r"4==4"),
        ("equal_equal_with_space", r"4=\;=4"),
        ("subscript_equal_equal", r"x_==4"),
        ("color", r"{\color{Blue}x^2}"),
        ("color_leading_whitespace", "{\\color  %\n  {Blue}x^2}"),
        ("color_rgb255", r"{\color[RGB]{255 ,0, 127}x^2}"),
        ("color_rgb_float", r"{\color[rgb]{1, 0.33,0.5}x^2}"),
        ("color_html_long", r"{\color[HTML]{f101a1}x^2}"),
        ("color_html_long_uppercase", r"{\color[HTML]{F101A1}x^2}"),
        ("textcolor", r"\textcolor{Blue}{x^2}"),
        ("textcolor_single_token_arg", r"a\textcolor{red}x"),
        ("textcolor_empty_arg", r"a\textcolor{red}{}b"),
        (
            "textcolor_nested",
            r"\textcolor{purple}{a\textcolor{green}{b}c}",
        ),
        ("hspace", r"\hspace{1cm}"),
        ("hspace_whitespace", r"\hspace{  4em }"),
        ("hspace_whitespace_in_between", r"\hspace{  4  em }"),
        ("kern", r"x\kern1em y"),
        ("kern_no_trailing_space", r"x\kern1.5emx"),
        ("kern_decimal_comma", r"x\kern1,5em y"),
        ("kern_leading_dot", r"x\kern.5em y"),
        ("kern_plus_sign", r"x\kern+2pt y"),
        ("kern_space_before_number", r"x\kern 1em y"),
        ("kern_space_before_unit", r"x\kern1 em y"),
        ("kern_negative", r"x\kern-1em y"),
        ("hskip", r"x\hskip1em y"),
        ("hskip_negative", r"x\hskip-1em y"),
        ("mkern", r"x\mkern9mu y"),
        ("mkern_negative", r"x\mkern-9mu y"),
        ("mskip", r"x\mskip3mu y"),
        ("mskip_negative", r"x\mskip-3mu y"),
        ("mspace", r"x\mspace{18mu} y"),
        ("math_spaces", r"x\qquad x\quad x\;x\:x\>x\,x\ x~x\space x"),
        ("negative_space", r"x \! x"),
        ("enspace", r"x \enspace x"),
        ("array_simple", r"\begin{array}{lcr} 0 & 1 & 2 \end{array}"),
        (
            "array_lines",
            r"\begin{array}{ |l| |rc| } 10 & 20 & 30\\ 4 & 5 & 6 \end{array}",
        ),
        (
            "array_many_lines",
            r"\begin{array}{ ||::|l } 10\\ 2 \end{array}",
        ),
        (
            "array_trailing_lines",
            r"\begin{array}{ c||: } 1\\ \hline 2 \end{array}",
        ),
        (
            "array_hlines",
            r"\begin{array}{cc} \hline 1 & 2 \\ \hline 3 & 4 \\ \hdashline 5 & 6 \\ \hline \end{array}",
        ),
        (
            "array_incomplete_row_hline",
            r"\begin{array}{cc}1 & 2\\\hline 3\end{array}",
        ),
        (
            "matrix_trailing_newline",
            r"\begin{matrix} a\\ b\\ \end{matrix}",
        ),
        (
            "matrix_trailing_double_newline",
            r"\begin{matrix} a\\ b\\ \\ \end{matrix}",
        ),
        (
            "array_trailing_newline_hline",
            r"\begin{array}{c} a\\ b\\ \hline \end{array}",
        ),
        (
            "array_hline_then_trailing_newline",
            r"\begin{array}{c} a\\ \hline \\ \end{array}",
        ),
        (
            "cases_trailing_newline",
            r"\begin{cases} a & b\\ c & d\\ \end{cases}",
        ),
        (
            "matrix_hlines",
            r"\begin{matrix} \hline 1 & 2 \\ \hline 3 & 4 \\ \hdashline 5 & 6 \\ \hline \end{matrix}",
        ),
        (
            "pmatrix_hlines",
            r"\begin{pmatrix} \hdashline 1 & 2 \\ \hline 3 & 4 \end{pmatrix}",
        ),
        (
            "vmatrix_hline",
            r"\begin{vmatrix} 1 & 2 \\ \hline 3 & 4 \end{vmatrix}",
        ),
        (
            "matrix_color_ends_at_column",
            r"\begin{matrix}\color{red} a & b\end{matrix}",
        ),
        (
            "matrix_color_ends_at_row",
            r"\begin{matrix}\color{red} a \\ \hline b\end{matrix}",
        ),
        (
            "matrix_style_ends_at_column",
            r"\begin{matrix}\displaystyle \sum & \sum\end{matrix}",
        ),
        ("color_continues_past_newline", r"\color{red}a\\ b"),
        (
            "matrix_over_in_cell",
            r"\begin{matrix} a \over b & c \end{matrix}",
        ),
        (
            "matrix_infix_frac_per_cell",
            r"\begin{matrix} x & a \choose b \\ c \over d & e \end{matrix}",
        ),
        (
            "matrix_over_style_ends_with_cell",
            r"\begin{matrix} a \over b & \mathchoice{D}{T}{S}{s} \end{matrix}",
        ),
        (
            "matrix_font_switch_ends_with_cell",
            r"\begin{matrix} \bf a & b \\ c \end{matrix}",
        ),
        (
            "matrix_font_switch_outside_env",
            r"\bf \begin{matrix} a & b \end{matrix}",
        ),
        (
            "matrix_script_at_cell_start",
            r"\begin{matrix} a &^2 b \\ _1 c \end{matrix}",
        ),
        (
            "subarray",
            r"\sum_{\begin{subarray}{c} 0 \le i \le m\\ 0 < j < n \end{subarray}}",
        ),
        (
            "smallmatrix",
            r"x = \left(\begin{smallmatrix} a & b \\ c & d \end{smallmatrix}\right) + y",
        ),
        (
            "smallmatrix_in_script",
            r"x_{\begin{smallmatrix} 1 & 2 \\ 3 & 4 \end{smallmatrix}}",
        ),
        (
            "smallmatrix_incomplete_row_hline",
            r"\begin{smallmatrix} 1 & 2 \\ \hline 3 \\ \end{smallmatrix}",
        ),
        (
            "smallmatrix_style_ends_at_column",
            r"\begin{smallmatrix}\displaystyle \sum & \sum\end{smallmatrix}",
        ),
        ("mod", r"a \equiv r \mod n"),
        ("mod_display_style", r"\displaystyle a \equiv r \mod n"),
        ("nested_custom_cmd", r"\ket{x\ket f} x"),
        ("and_between_letters", r"x\And x"),
        ("and_before_relation", r"x\And =x"),
        ("idotsint", r"x \idotsint ="),
        ("idotsint_with_limits", r"\idotsint\limits_0^1 xy"),
        ("dots_in_subscript", r"x_{\ldots\log}"),
        ("infix_double_bar", r"x \| y"),
        ("underset_tilde", r"\underset{z\sim Z}{\mathbb{E}}"),
        ("bra_and_ket", r"x\bra{\uparrow} + \ket{\downarrow}y"),
        ("mathbin", r"x\mathbin{|}y"),
        ("mathbin_no_braces", r"x\mathbin|y"),
        ("mathbin_paren", r"{\frac12\mathbin)y}"),
        ("mathbin_after_dots", r"\dots\mathbin+, \dots+"),
        ("mathbin_no_arg", r"x \mathbin{} y"),
        ("mathbin_mutli_arg", r"x \mathbin{++} y"),
        ("mathbin_letter", r"x \mathbin a y"),
        ("mathord", r"x\mathord{+}y"),
        ("mathord_no_braces", r"x\mathord+y"),
        ("mathord_relation", r"x\mathord{=}y"),
        ("mathord_less_than", r"x\mathord{<}y"),
        ("mathord_mutli_arg", r"x \mathord{++} y"),
        ("mathopen", r"x+\mathopen)y"),
        ("mathord_no_arg", r"x \mathord{} y"),
        ("mathclose", r"\mathclose(+x"),
        ("mathrel", r"y \mathrel , ="),
        ("mathpunct", r"y \mathpunct - x"),
        ("mathop", r"a\mathop{+}b"),
        ("mathinner", r"ab\mathinner{\text{inside}}cd"),
        ("comma_before_close_paren", r"4,)"),
        ("unicode_open_close", "⦃ a + b ⦄"),
        ("unicode_open_close_force", "⟅ a + b ⟆"),
        ("unicode_largeop", "∑_{i=0}^3 a + b"),
        ("unicode_largeop_force", "⅀_{i=0}^3 a + b"),
        ("unicode_largeop_force_limits", r#"⅀ \limits_{i=0}^3 a + b"#),
        ("unicode_largeop_with_displaylimits", r"⅀\displaylimits_0^1"),
        (
            "unicode_largeop_mixed_limits",
            r"⅀\nolimits_0\displaylimits^1\limits",
        ),
        (
            "unicode_largeop_mixed_limits_2",
            r"⅀\nolimits_0\limits^1\displaylimits",
        ),
        (
            "unicode_largeop_mixed_limits_3",
            r"⅀\displaylimits_0\limits^1\nolimits",
        ),
        ("unicode_op_not_large", "a ⨟ b"),
        ("unicode_op_not_large_limits", "⨟_{i=0}^3 a + b"),
        ("unicode_triple_bar", "x⦀x"),
        ("not_multichar_vs", r"\not \mathcal{CHANC}"),
        ("fake_prescript", r"_1^2 \frac{a}{b}"),
        ("fake_prescript_standalone", r"_1^2"),
        ("prescript", r"\prescript{1}{2}{\frac{a}{b}}"),
        ("prescript_2", r"\prescript{}{2}{\frac{a}{b}}"),
        ("prescript_postscript", r"\prescript{}{2}{\frac{a}{b}}_2^3"),
        (
            "prescript_postscript_2",
            r"\prescript{2}{}{\frac{a}{b}}^3_2",
        ),
        ("prescript_postscript_3", r"\prescript{3}{2}{\frac{a}{b}}_2"),
        ("prescript_postscript_4", r"\prescript{}{2}{\frac{a}{b}}^3"),
        (
            "prescript_inner_postscript",
            r"\prescript{}{2}{\frac{a}{b}^2_3}",
        ),
        ("prescript_sum", r"\prescript{1}{2}{\sum}^3_4"),
        ("sideset", r#"\sideset{^1_2}{_4^3}\sum"#),
        ("sideset_prime", r#"\sideset''\sum"#),
        ("sideset_prime_2", r#"\sideset'{}\sum"#),
        ("sideset_prime_3", r#"\sideset{}'\sum"#),
        ("sideset_prime_4", r#"\sideset{''^a_b}{''}\int"#),
        ("sideset_int", r#"\sideset{^1_2}{_4^3}\int"#),
        ("sideset_subsub", r#"\sideset{^1_2}{_4^3}\int^5_6"#),
        ("sideset_nogroup", r#"\sideset ab \int"#),
        (
            "sideset_extras",
            r#"\sideset{^1_2 aaaaa}{_4^3 bbbbb}\int^5_6"#,
        ),
        ("sideset_extras_2", r#"\sideset{a ^1_2}{b _4^3}\int^5_6"#),
        ("sideset_extras_3", r#"\sideset{a}{b}\int^5_6"#),
        (
            "sideset_underover",
            r#"\displaystyle{\sideset{^1_2}{_4^3}\int^5_6}"#,
        ),
        (
            "sideset_extras_underover",
            r#"\sideset{^1_2 aaaaa}{_4^3 bbbbb}\int^5_6"#,
        ),
        (
            "sideset_extras_2_underover",
            r#"\displaystyle{\sideset{a ^1_2}{b _4^3}\int^5_6}"#,
        ),
        (
            "sideset_extras_3_underover",
            r#"\displaystyle{\sideset{a}{b}\int^5_6}"#,
        ),
        ("unicode_prime", "a′"),
        ("unicode_prime_2", "a″"),
        ("unicode_prime_3", "a‴"),
        ("unicode_prime_4", "a⁗"),
        ("unicode_rprime_1", "a‵"),
        ("unicode_rprime_2", "a‶"),
        ("unicode_rprime_3", "a‷"),
        ("unicode_primealooza", "a‷″″′″‷′′‶‵^a_b"),
        ("unicode_primealooza_standalone", "‷″″′″‷′′‶‵"),
        (
            "colon_approx",
            r"a :\approx b \colonapprox c \Colonapprox d \coloncolonapprox e",
        ),
        (
            "colon_minus",
            r"a \colonminus b \colondash c \coloncolonminus d \Colondash e \Dashcolon f",
        ),
        (
            "colon_sim",
            r"a \colonsim b \Colonsim c \coloncolonsim d \simcolon e \Simcolon f \simcoloncolon g",
        ),
        ("colon_eq", r"a \Eqcolon b \Eqqcolon c"),
        ("dots_in_list", r"A,B,\dots,Z"),
        ("dots_in_list_space", r"A,B,\dots Z"),
        ("dots_in_ops", r"A + B +\dots +Z"),
        ("dots_in_ops_bold", r"A + B +\dots \boldsymbol{+}Z"),
        ("dots_in_ops_negative", r"A + B +\dots -Z"),
        ("dots_in_ops_eq", r"A = B =\dots =Z"),
        ("dots_in_integral", r"\int \dots dx"),
        ("dots_implicit_mul", r"A B \dots Z"),
        ("dots_implicit_trail", r"A B \dots"),
        ("dots_frac", r"\frac{A \dots}{B\dots}"),
        ("boxed", r"\boxed{abc}"),
        // Unlike `\boxed`, the content of an `\fbox` is text, so spaces are kept.
        ("fbox", r"\fbox{a b}"),
        ("fbox_single_token_arg", r"x + \fbox x"),
        ("fbox_empty_arg", r"\fbox{}"),
        ("angl", r"a_{\angl n} + a_\angln"),
        ("phase", r"\phase{-78^\circ}"),
        ("pod", r"a \equiv b \pod{m}"),
        ("pod_display_style", r"\displaystyle a \equiv b \pod{m}"),
        ("pmod_script_style", r"x^{a \equiv b \pmod{m}}"),
        // In a sequence, `\relax` produces nothing at all; as an argument it has to produce
        // an empty group, because the construct around it needs a child either way.
        ("relax", r"a\relax b"),
        ("relax_as_argument", r"x^\relax"),
        ("relax_between_relation_and_operand", r"x =\relax y"),
        ("mathchoice", r"\mathchoice{D}{T}{S}{SS}"),
        (
            "mathchoice_display_style",
            r"\displaystyle\mathchoice{D}{T}{S}{SS}",
        ),
        (
            "mathchoice_script_styles",
            r"x^{\mathchoice{D}{T}{S}{SS}} x^{x^{\mathchoice{D}{T}{S}{SS}}}",
        ),
        // Each alternative may consist of more than one token.
        ("mathchoice_multiple_tokens", r"\mathchoice{ab}{cd}{ef}{gh}"),
        // An empty alternative is legal and expands to nothing.
        ("mathchoice_empty", r"a\mathchoice{}{}{}{}b"),
        // The alternatives which don't apply are not typeset at all.
        (
            "mathchoice_unused_arg_not_typeset",
            r"\mathchoice{\frac}{x}{y}{z}",
        ),
        (
            "iddots",
            r"\begin{matrix} a & \iddots \\ \ddots & b \end{matrix}",
        ),
        (
            "nobreakspace",
            r"a\nobreakspace b + \text{c\nobreakspace d}",
        ),
        (
            "text_from_custom_cmd_arg_without_braces",
            r"\newcommand{\t}[1]{\text{#1}}\t+\t'",
        ),
        (
            "big_braket",
            r"\Braket{\phi|\dfrac{\partial^2}{\partial t^2}|\psi}",
        ),
        ("set", r"\set{x|x<5}"),
        ("big_set", r"\Set{ x | x<\dfrac 1 2 }"),
        ("set_without_vertical_line", r"\set{x}"),
        ("vertical_line_reset_after_set", r"\set{x|y}|z"),
        (
            "vertical_line_not_redefined_for_vert",
            r"\Braket{\phi\vert\psi}",
        ),
        ("big_set_class_lookahead", r"\Set{ = | x }"),
        ("set_class_lookahead", r"\set{ = | x }"),
        ("big_braket_class_lookahead", r"\Braket{=|x}"),
        ("raisebox_basic", r"\raisebox{1em}{foobar}"),
        (
            "url_in_text",
            r"\text{see \url{https://example.com/a\%20b\#frag} now}",
        ),
        (
            "url_with_size",
            r"\text{\large \url{http://ex.org/~u/a_b?c=1&d=2}}",
        ),
        ("url_in_textbf", r"\textbf{a \url{x.org} b}"),
        ("url_in_raisebox", r"\raisebox{2pt}{\url{x.org}}"),
        ("url_spaces", r"\text{a \url{ https://ex.org/ a b/ c } b}"),
        (
            "href_in_text",
            r"\text{see \href{https://ex.org/a\%20b}{the docs} now}",
        ),
        (
            "href_mixed_styles",
            r"\text{\href{https://ex.org}{the \textbf{docs}}}",
        ),
        ("href_in_textbf", r"\textbf{\href{x.org}{a}}"),
        ("href_with_size", r"\text{\large\href{x.org}{a}}"),
        ("href_unbraced_link_text", r"\text{\href{x.org}y z}"),
        ("href_in_raisebox", r"\raisebox{2pt}{\href{x.org}{a}}"),
        (
            "raisebox_in_href",
            r"\text{\href{x.org}{a\raisebox{1pt}{b}}}",
        ),
        ("url_in_href", r"\text{\href{x.org}{a \url{y.org} b}}"),
        ("href_mailto", r"\text{\href{mailto:a@b.org}{mail}}"),
        ("url_fragment_with_colon", r"\text{\url{\#sec:intro}}"),
        ("raisebox_negative", r"\raisebox{-1em}{foobar}"),
        (
            "raisebox_stack_same",
            r"\raisebox{1em}{\raisebox{1em}{foobar}}",
        ),
        (
            "raisebox_stack_different",
            r"\raisebox{1em}{\raisebox{1pt}{foobar}}",
        ),
        (
            "raisebox_multi",
            r"\raisebox{1em}{foo{\raisebox{1pt}{bar}}}",
        ),
        (
            "raisebox_multi_same",
            r"\raisebox{1em}{foo{\raisebox{1em}{bar}}}",
        ),
        (
            "raisebox_multi_cancel",
            r"\raisebox{1em}{foo{\raisebox{-1em}{bar}}}",
        ),
    ];

    let config = MathCoreConfig {
        pretty_print: PrettyPrint::Always,
        ..Default::default()
    };
    let converter = LatexToMathML::new(config, vec![]).unwrap();
    for (name, problem) in problems.into_iter() {
        let mathml = converter
            .convert_with_local_state(problem, MathDisplay::Inline)
            .unwrap_or_else(|e| panic!("failed to convert `{}` with error '{}'", problem, e));
        assert_snapshot!(name, &mathml.mathml, problem);
    }
}

/// The display environments make up a whole equation, so they are only allowed in block
/// equations, and so are `\tag` and `\label`.
#[test]
fn block_equations() {
    let problems = [
        ("tag_without_environment", r"x = 1 \tag{A}"),
        ("tag_star_without_environment", r"x = 1 \tag*{A}"),
        ("tag_in_group_without_environment", r"\frac{x \tag{3}}{2}"),
        (
            "tag_and_label_without_environment",
            r"x \label{eq:x} \tag{3} \quad \eqref{eq:x}",
        ),
        ("label_without_tag_or_environment", r"x \label{eq:x}"),
        ("notag_without_environment", r"x \notag"),
        (
            "tag_after_aligned",
            r"a = \begin{aligned}x\\y\end{aligned} \tag{A}",
        ),
        // In environments which are only a part of the equation, `\tag`, `\label` and
        // `\notag` apply to the equation (or the row of it) which they are in.
        ("tag_in_matrix", r"\begin{matrix}a\tag{A}\\b\end{matrix}"),
        (
            "tag_in_cases_in_align",
            r"\begin{align}a\\\begin{cases}b\\c\tag{C}\end{cases}\end{align}",
        ),
        (
            "label_in_matrix_in_equation",
            r"\begin{equation}\begin{pmatrix}a\label{a}\end{pmatrix}\quad\eqref{a}\end{equation}",
        ),
        (
            "notag_in_matrix_in_equation",
            r"\begin{equation}\begin{pmatrix}a\notag\end{pmatrix}\end{equation}",
        ),
        // `aligned` and `gathered` are cut off from the numbering, except for `\label`.
        (
            "label_in_aligned_in_equation",
            r"\begin{equation}\begin{aligned}x\label{a}\end{aligned}\quad\eqref{a}\end{equation}",
        ),
        (
            "notag_in_aligned_in_equation",
            r"\begin{equation}\begin{aligned}x\notag\end{aligned}\end{equation}",
        ),
        // `multline` is a single equation, whose number is shown in the last row.
        (
            "multline_star_tag_in_first_row",
            r"\begin{multline*}a\tag{A}\\b\end{multline*}",
        ),
        (
            "multline_label_in_first_row",
            r"\begin{multline}a\label{x}\\b\end{multline}",
        ),
        (
            "tag_and_notag_in_same_row",
            r"\begin{align}a\tag{A}\notag\\b\end{align}",
        ),
        (
            "align",
            r#"\begin{align} f ( x ) &= x^2 + 2 x + 1 \\ &= ( x + 1 )^2\end{align}"#,
        ),
        ("align_rel_then_amp", r#"\begin{align}&x\\=\;&2\end{align}"#),
        ("align_incomplete_row", r"\begin{align}1 & 2\\3\end{align}"),
        ("notag", r#"\begin{align} 1\notag\\2\end{align}"#),
        ("notag2", r#"\begin{align} 1\mathbf{\notag}\\2\end{align}"#),
        ("notag3", r#"\begin{align} \notag1\\2\end{align}"#),
        ("notag4", r#"\begin{align} 1\\\notag2\end{align}"#),
        ("tag", r#"\begin{align} 1\nonumber\tag{32}\\2\end{align}"#),
        (
            "tag2",
            r#"\begin{align} 1\mathbf{\tag{32}}\\2\tag{64}\end{align}"#,
        ),
        ("tag3", r#"\begin{align} 1\\2\nonumber\tag{32}\end{align}"#),
        ("tag4", r#"\begin{align*} 1\\2\tag{32}\end{align*}"#),
        ("tag5", r#"\begin{align*} \tag{32}1\\2\end{align*}"#),
        ("tag_with_non_number", r"\begin{align}x\tag{A1}\end{align}"),
        ("tag_with_empty", r"\begin{align} x \tag{} \\ y \end{align}"),
        (
            "tag_text_mode",
            r#"\begin{align} x \tag{a~b\"a} \\ y \tag*{\textbf{A} 1} \end{align}"#,
        ),
        (
            "tag_text_mode_eqref",
            r"\begin{align} x \label{l} \tag{\emph{x}y} \\ \eqref{l} \end{align}",
        ),
        ("tag_with_zero", r"\begin{align} x \tag{0} \\ y \end{align}"),
        (
            "tag_html_escape",
            r"\begin{align} x \tag{<b>} \\ y \end{align}",
        ),
        (
            "tag_star",
            r"\begin{align} 1\nonumber\tag*{32}\\2\end{align}",
        ),
        (
            "tag_star_in_align_star",
            r"\begin{align*} 1\tag*{A1}\\2\end{align*}",
        ),
        (
            "tag_star_with_label",
            r"\begin{align*} 1\label{eq:1}\tag*{32}\\2\eqref{eq:1}\end{align*}",
        ),
        ("label", r#"\begin{align} 1\label{eq:1}\\2\end{align}"#),
        (
            "label_and_tag",
            r#"\begin{align*} 1\label{eq:1}\tag{32}\\2\end{align*}"#,
        ),
        (
            "label_in_subscript",
            r#"\begin{align} 1_{x\label{eq:1}}\\2\end{align}"#,
        ),
        (
            "eqref",
            r#"\begin{align} 1\label{eq:1}\\\eqref{eq:1}\end{align}"#,
        ),
        (
            "label_on_last_row",
            r#"\begin{align} 1\label{eq:1}\\2\label{eq:2}\end{align}"#,
        ),
        (
            "label_on_only_equation_row",
            r#"\begin{equation} x\label{eq:1}\end{equation}"#,
        ),
        (
            "simple_forward_ref",
            r#"\begin{align}\eqref{a}\\x\label{a}\end{align}"#,
        ),
        (
            "label_url_escape",
            r#"\begin{align} 1\label{ !()*+,-./0:;<=>?@|}\\\eqref{ !()*+,-./0:;<=>?@|}\end{align}"#,
        ),
        (
            "label_on_multline_last_row",
            r#"\begin{multline} a\\b\\c\label{eq:m}\end{multline}"#,
        ),
        ("align_star", r#"\begin{align*}x&=1\\y=2\end{align*}"#),
        ("align_with_frac", r#"\begin{align}\frac1{2+3}\end{align}"#),
        ("equation", r#"\begin{equation}x\\=1\end{equation}"#),
        ("equation_star", r#"\begin{equation*}x\\=1\end{equation*}"#),
        ("gather", r#"\begin{gather}x=1\\y=2\end{gather}"#),
        (
            "gather_nonumber_tag",
            r#"\begin{gather}x=1\nonumber\\\tag{32}y=2\end{gather}"#,
        ),
        (
            "gather_star",
            r#"\begin{gather*}x=1\\y=2\tag{1}\end{gather*}"#,
        ),
        ("multline", r#"\begin{multline}x=\\1+\\2\end{multline}"#),
        (
            "multline_tag",
            r#"\begin{multline}x=\tag{4}\\1+\\2\end{multline}"#,
        ),
        (
            "multline_with_shove",
            r#"\begin{multline}\shoveright a\\\shoveleft b\\c\end{multline}"#,
        ),
        (
            "equal_subscript_before_ampersand",
            r"\begin{align}a=_2&b\end{align}",
        ),
        (
            "gather_trailing_newline",
            r"\begin{gather} a\\ b\\ \end{gather}",
        ),
        (
            "align_color_ends_at_row",
            r"\begin{align}\color{red} a &= b \\ c &= d\end{align}",
        ),
        (
            "align_surrounded_by_whitespace",
            "  \\begin{align}x\\end{align}\n ",
        ),
        (
            "align_after_definition",
            r"\newcommand{\x}{y}\begin{align}\x\end{align}",
        ),
        (
            "align_from_custom_command",
            r"\newcommand{\x}{\begin{align}}\x y\end{align}",
        ),
        (
            "aligned_in_equation",
            r"\begin{equation}\begin{aligned}x&=1\\y&=2\end{aligned}\end{equation}",
        ),
        (
            "label_with_tilde",
            r"\begin{equation}x\label{a~b}\quad\eqref{a~b}\end{equation}",
        ),
        (
            "label_with_tilde_from_custom_cmd_arg",
            r"\newcommand{\lab}[1]{x\label{#1}}\begin{equation}\lab~\quad\eqref{~}\end{equation}",
        ),
        (
            "label_with_plus_from_custom_cmd_arg",
            r"\newcommand{\lab}[1]{x\label{#1}}\begin{equation}\lab+\quad\eqref{+}\end{equation}",
        ),
        (
            "label_with_quotes",
            r#"\begin{equation}x\label{"a`<}\quad\eqref{"a`<}\end{equation}"#,
        ),
    ];

    let config = MathCoreConfig {
        pretty_print: PrettyPrint::Always,
        ..Default::default()
    };
    let converter = LatexToMathML::new(config, vec![]).unwrap();
    for (name, problem) in problems.into_iter() {
        let mathml = converter
            .convert_with_local_state(problem, MathDisplay::Block)
            .unwrap_or_else(|e| panic!("failed to convert `{}` with error '{}'", problem, e));
        assert_snapshot!(name, &mathml.mathml, problem);
    }
}

/// The upper-case Greek letters, paired with the commands that produce them.
///
/// U+03A2 is unassigned, so the range has a hole between `Ρ` and `Σ`.
const GREEK_CAPITALS: [(char, &str); 24] = [
    ('Α', r"\Alpha"),
    ('Β', r"\Beta"),
    ('Γ', r"\Gamma"),
    ('Δ', r"\Delta"),
    ('Ε', r"\Epsilon"),
    ('Ζ', r"\Zeta"),
    ('Η', r"\Eta"),
    ('Θ', r"\Theta"),
    ('Ι', r"\Iota"),
    ('Κ', r"\Kappa"),
    ('Λ', r"\Lambda"),
    ('Μ', r"\Mu"),
    ('Ν', r"\Nu"),
    ('Ξ', r"\Xi"),
    ('Ο', r"\Omicron"),
    ('Π', r"\Pi"),
    ('Ρ', r"\Rho"),
    ('Σ', r"\Sigma"),
    ('Τ', r"\Tau"),
    ('Υ', r"\Upsilon"),
    ('Φ', r"\Phi"),
    ('Χ', r"\Chi"),
    ('Ψ', r"\Psi"),
    ('Ω', r"\Omega"),
];

/// A directly typed upper-case Greek letter must behave exactly like the command for it.
///
/// In `unicode-math`'s default `math-style=TeX`, upper-case Greek is upright, so `Α` is the
/// `\Alpha` case (upright, and affected by math alphabets), not the `\varAlpha` case (italic,
/// and immune to them).
///
/// The templates deliberately avoid a space after the command, because `\Alpha x` and `Αx`
/// are not the same input.
#[test]
fn unicode_greek_capitals_match_commands() {
    let templates = [
        "@",
        r"\mathrm{@}",
        r"\mathbf{@}",
        r"\mathit{@}",
        r"\mathsf{@}",
        r"\boldsymbol{@}",
        r"\symbf{@}",
        // A letter run: the directly typed letter has to join the surrounding `<mi>`.
        r"\mathrm{x@}",
        r"\mathrm{@@}",
        r"@_2",
    ];

    let config = MathCoreConfig {
        pretty_print: PrettyPrint::Always,
        ..Default::default()
    };
    let converter = LatexToMathML::new(config, vec![]).unwrap();
    let convert = |latex: &str| {
        converter
            .convert_with_local_state(latex, MathDisplay::Inline)
            .unwrap_or_else(|e| panic!("failed to convert `{latex}` with error '{e}'"))
            .mathml
    };

    for (letter, command) in GREEK_CAPITALS {
        for template in templates {
            let direct = template.replace('@', letter.encode_utf8(&mut [0u8; 4]));
            let via_command = template.replace('@', command);
            assert_eq!(
                convert(&direct),
                convert(&via_command),
                "`{direct}` and `{via_command}` must produce the same MathML",
            );
        }
    }
}

/// A directly typed upper-case Greek letter is rendered upright.
///
/// A single-character `<mi>` is italicized by MathML Core's `math-auto` text transform, and
/// that transform covers U+0391–U+03A9, so upright has to be spelled out with
/// `mathvariant="normal"`.
#[test]
fn unicode_greek_capitals_are_upright() {
    let config = MathCoreConfig {
        pretty_print: PrettyPrint::Always,
        ..Default::default()
    };
    let converter = LatexToMathML::new(config, vec![]).unwrap();
    let convert = |latex: &str| {
        converter
            .convert_with_local_state(latex, MathDisplay::Inline)
            .unwrap_or_else(|e| panic!("failed to convert `{latex}` with error '{e}'"))
            .mathml
    };

    for (letter, _) in GREEK_CAPITALS {
        for latex in [letter.to_string(), format!(r"\mathrm{{{letter}}}")] {
            let mathml = convert(&latex);
            assert!(
                mathml.contains(r#"<mi mathvariant="normal">"#),
                "`{latex}` must be upright, but produced:\n{mathml}",
            );
        }
    }

    // Lower-case Greek, and the variant letters, stay italic and are not affected by
    // math alphabets, just like `\alpha` and `\varGamma`.
    for latex in ["α", r"\mathrm{α}", "ϑ", r"\mathrm{ϵ}", r"\mathrm{ϴ}"] {
        let mathml = convert(latex);
        assert!(
            !mathml.contains("mathvariant"),
            "`{latex}` must stay italic, but produced:\n{mathml}",
        );
    }
}

/// A directly typed Greek letter is valid in text mode, where the commands are not.
#[test]
fn unicode_greek_in_text_mode() {
    let config = MathCoreConfig {
        pretty_print: PrettyPrint::Always,
        ..Default::default()
    };
    let converter = LatexToMathML::new(config, vec![]).unwrap();

    for (letter, command) in GREEK_CAPITALS {
        let direct = format!(r"\text{{{letter}}}");
        let mathml = converter
            .convert_with_local_state(&direct, MathDisplay::Inline)
            .unwrap_or_else(|e| panic!("failed to convert `{direct}` with error '{e}'"));
        assert!(
            mathml.mathml.contains(&format!("<mtext>{letter}</mtext>")),
            "`{direct}` must produce the letter in an `<mtext>`, but produced:\n{}",
            mathml.mathml,
        );

        let via_command = format!(r"\text{{{command}}}");
        assert!(
            converter
                .convert_with_local_state(&via_command, MathDisplay::Inline)
                .is_err(),
            "`{via_command}` must be rejected in text mode",
        );
    }
}

#[test]
fn forward_references_test() {
    let latex_snippets = [
        (r"\eqref{eq:a}", MathDisplay::Inline),
        (
            r"\begin{align} 1\\2\label{eq:a}\end{align}",
            MathDisplay::Block,
        ),
    ];

    let config = MathCoreConfig {
        pretty_print: PrettyPrint::Always,
        ..Default::default()
    };
    let converter = LatexToMathML::new(config, vec![]).unwrap();
    let result = converter.convert_all(&latex_snippets);
    let snippet1 = result[0].as_ref().unwrap();
    let snippet2 = result[1].as_ref().unwrap();
    assert_snapshot!("forward_ref_snippet1", snippet1.mathml, latex_snippets[0].0);
    assert_snapshot!("forward_ref_snippet2", snippet2.mathml, latex_snippets[1].0);
}

#[test]
fn style_before_infix_fraction_stays_in_numerator() {
    let converter = LatexToMathML::new(MathCoreConfig::default(), vec![]).unwrap();
    for (input, grouped) in [
        (
            r"{\scriptstyle a \over \scriptstyle b}",
            r"{{\scriptstyle a} \over \scriptstyle b}",
        ),
        (
            r"{x+\displaystyle a \choose b}",
            r"{x+{\displaystyle a} \choose b}",
        ),
        (r"{x+\color{red} a \atop b}", r"{x+{\color{red} a} \atop b}"),
    ] {
        let convert = |latex: &str| {
            converter
                .convert_with_local_state(latex, MathDisplay::Inline)
                .unwrap()
                .mathml
        };
        assert_eq!(convert(input), convert(grouped), "{input}");
    }
}

/// Every bracket without a closing one used to double the time, so this never finished.
#[test]
fn unclosed_brackets_are_fast() {
    let converter = LatexToMathML::new(MathCoreConfig::default(), vec![]).unwrap();
    for pattern in ["(", "[a", "((a)", r"\langle ", r"a(\sin "] {
        let latex = pattern.repeat(500);
        let result = converter.convert_with_local_state(&latex, MathDisplay::Inline);
        assert!(result.is_ok(), "failed to convert many `{pattern}`");
    }
}
