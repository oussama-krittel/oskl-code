use super::{Block, Markdown, PENDING};

#[test]
fn a_pull_requests_text_draws_its_mermaid_diagrams() {
    let text = "Flow:\n\n```mermaid\ngraph TD; Open-->Review\n```\n";
    let first = Markdown::parse_doc(text);
    assert!(first.0.iter().any(|b| matches!(b, Block::MermaidPending)), "drawn in the background, a placeholder meanwhile");
    for job in PENDING.with(|p| std::mem::take(&mut *p.borrow_mut())) {
        job.draw().expect("drawn");
    }
    assert!(Markdown::parse_doc(text).0.iter().any(|b| matches!(b, Block::Mermaid(Ok(_), _))), "then the picture");
}
