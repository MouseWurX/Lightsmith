// Reads a PDF as a knowledge pack's build does, with its marked equations read by the two models (equation_reader_run.rs)
// through a brain's own settings (BOB_CONFIG or BOB_AGENT_DIR), and prints the text and how the equations went.
// Checking tool, not part of the app.
use lightsmith_brain::{equation_reader_run, home::Home, Brain};

fn main() {
    let path = std::env::args().nth(1).expect("usage: read_equations <file.pdf>");
    let bytes = std::fs::read(&path).expect("read the file");
    let brain = Brain::new(Home::from_env(&|k| std::env::var(k).ok()).expect("a brain's settings"));
    let (text, line) = equation_reader_run::during(&brain, "try", || equation_reader_run::pdf_text(&bytes));
    println!("{}\n\n===== {line}", text.expect("read the PDF"));
}
