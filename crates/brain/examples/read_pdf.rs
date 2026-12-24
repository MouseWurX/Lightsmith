// Reads a PDF with Lightwell's reader and prints the pieces it cuts the text into, so a person can
// compare each equation, table and stated fact with the page. Checking tool, not part of the app.
use lightsmith_brain::{page_pieces, pdf_layout};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: read_pdf <file.pdf> [--text]");
    let raw = args.next().as_deref() == Some("--text");
    let bytes = std::fs::read(&path).expect("read the file");
    let text = pdf_layout::pdf_text(&bytes).expect("read the PDF");
    if raw {
        println!("{text}");
        return;
    }
    let pieces = page_pieces::pieces(&text);
    println!("# {} pieces, {} characters of text", pieces.len(), text.chars().count());
    for (i, (title, body)) in pieces.iter().enumerate() {
        println!("\n===== piece {} | {} | {} characters", i + 1, title, body.chars().count());
        println!("{body}");
    }
}
