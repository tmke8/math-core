use math_core::{DocumentConverter, LatexToMathML, MathCoreConfig, MathDisplay};

fn equation(body: &str) -> String {
    format!(r"\begin{{equation}}{body}\end{{equation}}")
}

/// The snippets of a small document with numbered equations, a label and a reference to it.
fn snippets() -> Vec<(String, MathDisplay)> {
    vec![
        (equation(r"a = 1 \label{eq:a}"), MathDisplay::Block),
        (equation("b = 2"), MathDisplay::Block),
        (r"\eqref{eq:a}".to_string(), MathDisplay::Inline),
        (equation("c = 3"), MathDisplay::Block),
    ]
}

#[test]
fn test_same_output_as_global_state() {
    let config = MathCoreConfig::default();
    let converter = LatexToMathML::new(config.clone(), vec![]).unwrap();
    let mut stateful = LatexToMathML::new(config, vec![]).unwrap();

    let mut doc = converter.document_converter();
    for (latex, display) in snippets() {
        let expected = stateful
            .convert_with_global_state(&latex, display)
            .unwrap()
            .mathml;
        let actual = doc.convert(&latex, display).unwrap().mathml;
        assert_eq!(actual, expected, "{latex}");
    }
}

#[test]
fn test_documents_are_independent() {
    let converter = LatexToMathML::new(MathCoreConfig::default(), vec![]).unwrap();
    let mut doc1 = converter.document_converter();
    let mut doc2 = converter.document_converter();

    // Interleave the two documents; each counts its own equations.
    for n in 1..=3 {
        for doc in [&mut doc1, &mut doc2] {
            let output = doc.convert(&equation("x"), MathDisplay::Block).unwrap();
            assert!(
                output.mathml.contains(&format!("({n})")),
                "{}",
                output.mathml
            );
        }
    }

    // A label of one document is unknown in the other.
    doc1.convert(&equation(r"y \label{eq:y}"), MathDisplay::Block)
        .unwrap();
    let in_doc1 = doc1.convert(r"\eqref{eq:y}", MathDisplay::Inline).unwrap();
    let in_doc2 = doc2.convert(r"\eqref{eq:y}", MathDisplay::Inline).unwrap();
    assert!(in_doc1.mathml.contains("(4)"), "{}", in_doc1.mathml);
    assert!(!in_doc2.mathml.contains("(4)"), "{}", in_doc2.mathml);
}

#[test]
fn test_definitions_are_independent() {
    let config = MathCoreConfig {
        global_group: true,
        ..Default::default()
    };
    let converter = LatexToMathML::new(config, vec![]).unwrap();
    let mut doc1 = converter.document_converter();
    let mut doc2 = converter.document_converter();

    doc1.convert(r"\newcommand{\zz}{\mathbb{Z}}", MathDisplay::Inline)
        .unwrap();
    assert!(doc1.convert(r"\zz", MathDisplay::Inline).is_ok());
    assert!(doc2.convert(r"\zz", MathDisplay::Inline).is_err());
    // A new document doesn't see the definition either.
    assert!(
        converter
            .document_converter()
            .convert(r"\zz", MathDisplay::Inline)
            .is_err()
    );
}

#[test]
fn test_converter_state_untouched() {
    let mut converter = LatexToMathML::new(MathCoreConfig::default(), vec![]).unwrap();
    {
        let mut doc = converter.document_converter();
        for (latex, display) in snippets() {
            doc.convert(&latex, display).unwrap();
        }
    }
    let output = converter
        .convert_with_global_state(&equation("x"), MathDisplay::Block)
        .unwrap();
    assert!(output.mathml.contains("(1)"), "{}", output.mathml);
}

#[test]
fn test_parallel_documents() {
    fn assert_send<T: Send>() {}
    fn assert_sync<T: Sync>() {}
    assert_send::<DocumentConverter<'static>>();
    assert_sync::<LatexToMathML>();

    let converter = LatexToMathML::new(MathCoreConfig::default(), vec![]).unwrap();
    let expected: Vec<String> = {
        let mut doc = converter.document_converter();
        snippets()
            .into_iter()
            .map(|(latex, display)| doc.convert(&latex, display).unwrap().mathml)
            .collect()
    };

    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    let mut doc = converter.document_converter();
                    snippets()
                        .into_iter()
                        .map(|(latex, display)| doc.convert(&latex, display).unwrap().mathml)
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(handle.join().unwrap(), expected);
        }
    });
}
