//! The text of a PDF, from macOS's PDFKit (as Preview.app selects it) or, elsewhere, from the page's own letters: what a drag between two
//! points, a double click (a word) or a triple click (a line) selects, where it is on the page
//! (to highlight), and the text to copy. Points are given as fractions of the page as shown
//! (0..1 across, 0..1 down), so they hold at any zoom.

use std::collections::HashMap;

#[cfg(not(target_os = "macos"))]
pub use crate::pdf_text_other::PdfText;
#[cfg(target_os = "macos")]
pub use crate::pdf_text_mac::PdfText;

/// A place on a page: its index, and the fractions across and down the page as shown.
pub type Spot = (usize, f32, f32);

/// What's selected: its text, and on each page the boxes to highlight (fractions of the page
/// as shown: left, top, right, bottom).
#[derive(Clone, Debug, Default)]
pub struct Picked {
    pub text: String,
    pub boxes: HashMap<usize, Vec<[f32; 4]>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page 400×200 with two lines of text, written by hand.
    fn sample() -> std::path::PathBuf {
        let content = "BT /F1 20 Tf 20 150 Td (Hello brave world) Tj 0 -40 Td (Second line here) Tj ET";
        let objs = [
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>".to_string(),
            format!("<</Length {}>>stream\n{content}\nendstream", content.len()),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string(),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj{o}endobj\n", i + 1));
        }
        let xref = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1));
        for o in offsets {
            pdf.push_str(&format!("{o:010} 00000 n \n"));
        }
        pdf.push_str(&format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1));
        let p = std::env::temp_dir().join(format!("oskl-text-{}.pdf", std::process::id()));
        std::fs::write(&p, pdf).unwrap();
        p
    }

    #[test]
    fn words_lines_drags_and_everything() {
        let p = sample();
        let t = PdfText::open(&p).expect("opens");
        // "brave" sits around x 80..130 of 400, the first line at y 150 of 200 (a quarter down).
        let word = t.around((0, 0.26, 0.23), false).expect("a word");
        assert_eq!(word.text, "brave");
        let b = word.boxes[&0][0];
        assert!(b[0] > 0.15 && b[2] < 0.4 && b[1] < 0.25 && b[3] > 0.2, "{b:?}");
        assert_eq!(t.around((0, 0.1, 0.43), true).expect("a line").text.trim(), "Second line here");
        let drag = t.between((0, 0.26, 0.23), (0, 0.2, 0.43)).expect("a drag");
        // From the letter under the press (inside "brave") to the one under the release.
        assert!(drag.text.contains("ve world\nSec") && !drag.text.contains("Hello") && !drag.text.contains("here"), "{:?}", drag.text);
        assert_eq!(drag.boxes[&0].len(), 2, "one box per line");
        // Backwards gives the same.
        assert_eq!(t.between((0, 0.2, 0.43), (0, 0.26, 0.23)).unwrap().text, drag.text);
        let all = t.everything().expect("everything");
        assert!(all.text.contains("Hello brave world") && all.text.contains("Second line here"));
        std::fs::remove_file(p).ok();
    }
}
