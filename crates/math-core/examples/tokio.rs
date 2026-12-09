//! Converting several documents concurrently in an async application.
//!
//! One `LatexToMathML` is created at startup and shared between tasks through an `Arc`. Each
//! task converts one document with its own `DocumentConverter`, so equation numbers, labels and
//! global definitions don't leak from one document into another.
//!
//! Run with `cargo run -p math-core --example tokio`.

use std::sync::Arc;

use math_core::{LatexToMathML, MathCoreConfig, MathDisplay};

/// A document is a sequence of LaTeX snippets, in the order in which they appear in it.
type Document = Vec<(&'static str, MathDisplay)>;

fn documents() -> Vec<Document> {
    vec![
        vec![
            (
                r"\begin{equation}E = mc^2 \label{eq:energy}\end{equation}",
                MathDisplay::Block,
            ),
            (r"\eqref{eq:energy}", MathDisplay::Inline),
        ],
        vec![
            // With the default config, a `\gdef` stays defined for the rest of this document,
            // but it is not visible in the other documents.
            (r"\gdef\field{\mathbb{F}}", MathDisplay::Inline),
            (
                r"\begin{equation}x \in \field\end{equation}",
                MathDisplay::Block,
            ),
            (
                r"\begin{equation}y \in \field\end{equation}",
                MathDisplay::Block,
            ),
        ],
        vec![
            // The other document's definition of `\field` is unknown here, so this is an error.
            (r"\field", MathDisplay::Inline),
            (
                r"\begin{equation}a^2 + b^2 = c^2\end{equation}",
                MathDisplay::Block,
            ),
        ],
    ]
}

/// Convert all snippets of a document, one after the other.
///
/// The `DocumentConverter` borrows from `converter`, which the task owns, and it is kept
/// across `.await` points; this works because it is `Send`.
async fn convert_document(converter: Arc<LatexToMathML>, document: Document) -> Vec<String> {
    let mut doc = converter.document_converter();
    let mut outputs = Vec::new();
    for (latex, display) in document {
        let output = match doc.convert(latex, display) {
            Ok(result) => result.mathml,
            Err(err) => format!("error: {}", err.error_message()),
        };
        outputs.push(output);
        // In a real application, this might be where the next snippet is read from a network
        // connection or a database.
        tokio::task::yield_now().await;
    }
    outputs
}

#[tokio::main]
async fn main() {
    // The converter is created once and is then only ever used through shared references.
    let converter = Arc::new(LatexToMathML::new(MathCoreConfig::default(), vec![]).unwrap());

    // Each task gets its own clone of the `Arc`, because a spawned task can't borrow from
    // `main`.
    let tasks: Vec<_> = documents()
        .into_iter()
        .map(|document| tokio::spawn(convert_document(Arc::clone(&converter), document)))
        .collect();

    let mut results = Vec::new();
    for (i, task) in tasks.into_iter().enumerate() {
        let outputs = task.await.unwrap();
        println!("Document {}:", i + 1);
        for output in &outputs {
            println!("  {output}");
        }
        results.push(outputs);
    }

    // Check that each document was converted on its own.
    let [doc1, doc2, doc3] = results.as_slice() else {
        panic!("expected three documents");
    };
    // The reference resolves to the equation with the label.
    assert!(doc1[0].contains("(1)"));
    assert!(doc1[1].contains(r##"<a href="#eq:energy">(1)</a>"##));
    // The definition is available in the rest of its document, and equations are numbered
    // from 1.
    assert!(doc2[1].contains("𝔽") && doc2[1].contains("(1)"));
    assert!(doc2[2].contains("𝔽") && doc2[2].contains("(2)"));
    // Neither the definition nor the equation count of the other documents leak into this
    // one.
    assert_eq!(doc3[0], r#"error: Unknown command "\field"."#);
    assert!(doc3[1].contains("(1)"));

    // Converting is CPU-bound work. For a large document, it can be moved off the async
    // worker threads with `spawn_blocking`, which needs an owned `Arc` in the same way.
    let large_document: Vec<String> = (1..=1000)
        .map(|n| format!(r"\begin{{equation}}x_{{{n}}} = {n}\end{{equation}}"))
        .collect();
    let converter = Arc::clone(&converter);
    let last = tokio::task::spawn_blocking(move || {
        let mut doc = converter.document_converter();
        let mut last = None;
        for latex in &large_document {
            last = Some(doc.convert(latex, MathDisplay::Block).unwrap().mathml);
        }
        last
    })
    .await
    .unwrap();
    let last = last.unwrap();
    println!("Last equation of the large document:\n  {last}");
    assert!(last.contains("(1000)"));
}
